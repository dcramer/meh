use super::{
    changes::handler_of, delivery::delivers, is_moot, look_again, looks_at_all_again, waits_again,
};
use crate::{
    Gateway, Result, View,
    base::work::{Did, Next},
    components::threads::schedule_job,
    shared::permissions::{
        Applied, CHANGED_SINCE_THE_YES, GuardedAction, Look, Moot, approved, no_longer_applies, one,
    },
};
use meh_link::{
    api::background_jobs::{JobKey, JobKind},
    rpc::RpcError,
};
use meh_proto::id::PermissionId;
use std::time::Duration;
use tokio::time::timeout;

const ALL_THAT_WAIT: &str = "waiting";
const PREPARES_WITHIN: Duration = Duration::from_secs(5 * 60);
const TOOK_TOO_LONG: &str = "it took too long";

pub enum CarriedOut {
    Done,
    IsMoot(Moot),
    WaitsAgain(String),
}

pub async fn carry_out<A: GuardedAction>(gateway: Gateway, id: PermissionId) -> Result<CarriedOut> {
    let approval = gateway.with(|core| {
        let view = core.view();
        let Some(approval) = approved::<A>(&view, id)? else {
            return Ok(Err(CarriedOut::Done));
        };
        Result::Ok(match no_longer_applies(&view, &approval)? {
            None | Some(Applied::Done(_)) => Ok(approval),
            Some(Applied::Moot(moot)) => Err(CarriedOut::IsMoot(moot)),
            Some(Applied::Changed) => Err(CarriedOut::WaitsAgain(CHANGED_SINCE_THE_YES.to_owned())),
        })
    })?;
    let approval = match approval {
        Ok(approval) => approval,
        Err(ended) => return Ok(ended),
    };
    let look = Look::new(gateway.clone());
    let prepares = async {
        match A::why_not(&look, &approval).await? {
            Some(why) => Ok(Err(why)),
            None => A::prepare(&look, &approval).await.map(Ok),
        }
    };
    let prepared = timeout(PREPARES_WITHIN, prepares).await;
    let prepared = prepared.unwrap_or_else(|_| Err(RpcError::from(TOOK_TOO_LONG).into()));
    let prepared = match prepared {
        Ok(Err(why)) => return Ok(CarriedOut::IsMoot(Moot::Gone(why))),
        Ok(Ok(prepared)) => Ok(prepared),
        Err(error) => Err(error),
    };
    gateway.with(|core| {
        core.view().still_works()?;
        let applied = prepared.and_then(|its| core.apply_approved(approval, its));
        Ok(match applied {
            Ok(Applied::Done(_)) => CarriedOut::Done,
            Ok(Applied::Moot(moot)) => CarriedOut::IsMoot(moot),
            Ok(Applied::Changed) => CarriedOut::WaitsAgain(CHANGED_SINCE_THE_YES.to_owned()),
            Err(error) => CarriedOut::WaitsAgain(error.to_string()),
        })
    })
}

pub fn carries_out(view: &mut View, id: PermissionId) {
    let key = JobKey::new(JobKind::Permissions, id.to_string());
    schedule_job(view, key, move |gateway| does(gateway, id));
}

pub fn looks_again(view: &mut View) {
    let key = JobKey::new(JobKind::Permissions, ALL_THAT_WAIT);
    schedule_job(view, key, async |gateway: Gateway| {
        gateway.with(looks_at_all_again);
        Ok(Next::Never)
    });
}

async fn does(gateway: Gateway, id: PermissionId) -> Did {
    let request = gateway.with(|core| core.view().read(|db| one(db, id)))?;
    let Some(kind) = request.as_ref().and_then(handler_of) else {
        return Ok(Next::Never);
    };
    let did = (kind.carry_out)(gateway.clone(), id).await?;
    gateway.with(|core| {
        let view = core.view();
        let Some(request) = view.read(|db| one(db, id))? else {
            return Ok(Next::Never);
        };
        match did {
            CarriedOut::Done => delivers(&mut core.view(), &request),
            CarriedOut::IsMoot(moot) => is_moot(core, request, &moot)?,
            CarriedOut::WaitsAgain(why) => {
                waits_again(core, request, &why)?;
                look_again(core, id)?;
            }
        }
        Ok(Next::Never)
    })
}
