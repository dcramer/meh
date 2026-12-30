use super::{delivery::delivers, save};
use crate::{
    Core, Gateway, Keep, Result, View, While,
    base::work::Next,
    components::{extensions::has_it_there, threads::schedule_job},
    now_ms,
    shared::{
        permissions::{Asked, AskedBy, StoredRequest, awaited, forget_awaited},
        sign_ins,
    },
};
use meh_link::{
    api::{
        background_jobs::{JobKey, JobKind},
        connectors::WayIn,
    },
    shared::{ProjectAccess, ToolOwner},
    text_sanitize::on_one_line,
};
use meh_proto::id::{PermissionId, ThreadId};

const SIGNED_IN: &str = "signed in";

enum SignIn {
    Missing,
    Ready(String),
    Gone,
}

fn sign_in_of(view: &View, thread: ThreadId, whose: ToolOwner) -> SignIn {
    let index = view.index();
    let settings = &index.state;
    let listed = index.threads.get(&thread);
    let Some(listed) = listed.filter(|its| its.summary.archived.is_none()) else {
        return SignIn::Gone;
    };
    if listed.target.space().is_some() {
        return SignIn::Gone;
    }
    let Ok(name) = sign_ins::name(settings, whose) else {
        return SignIn::Gone;
    };
    let name = on_one_line(&name);
    let target = listed.target;
    let by = AskedBy { thread, target };
    let (is_there, state) = match whose {
        ToolOwner::Connector(id) => {
            let access = settings.connector_access(id, target);
            (access == ProjectAccess::On, index.connectors.get(&id))
        }
        ToolOwner::Extension(id) if !settings.has_on(id.as_str()) => return SignIn::Gone,
        ToolOwner::Extension(id) => {
            let is_there = has_it_there(index, settings, by, id.as_str());
            let is_its = settings.is_signed_in(id);
            (is_there && is_its, index.services.get(id.as_str()))
        }
    };
    if !is_there || state.is_some_and(|its| its.wants_sign_in(false).is_some()) {
        return SignIn::Missing;
    }
    if state.is_some_and(|its| matches!(its.way_in, WayIn::Keys { .. })) {
        return SignIn::Ready(format!("added a key for {name}"));
    }
    match sign_ins::of(view, whose).is_some_and(|its| !its.is_over) {
        true => SignIn::Ready(format!("signed in to {name}")),
        false => SignIn::Missing,
    }
}

pub(super) fn follow_sign_ins(view: &mut View) {
    let all = view.read(awaited).unwrap_or_else(|error| {
        meh_telemetry::report!(error, "couldn't read which sign-ins agents wait for");
        vec![]
    });
    let is_over = |(thread, entry): &(ThreadId, meh_link::api::permissions::AwaitedSignIn)| {
        !matches!(sign_in_of(view, *thread, entry.whose), SignIn::Missing)
    };
    if !all.iter().any(is_over) {
        return;
    }
    let key = JobKey::new(JobKind::Permissions, SIGNED_IN);
    schedule_job(view, key, async |gateway: Gateway| {
        gateway.with(tells_all_who_wait)?;
        Ok(Next::Never)
    });
}

fn tells_all_who_wait(core: &mut Core) -> Result<()> {
    let mut failed = Ok(());
    for (thread, entry) in core.view().read(awaited)? {
        let told = tells(core, thread, entry.whose);
        failed = failed.and(told);
    }
    failed
}

fn tells(core: &mut Core, thread: ThreadId, whose: ToolOwner) -> Result<()> {
    let request = match sign_in_of(&core.view(), thread, whose) {
        SignIn::Missing => return Ok(()),
        SignIn::Gone => None,
        SignIn::Ready(what) => {
            let now_ms = now_ms();
            let id = PermissionId::made_at(now_ms);
            let asked = Asked {
                id,
                thread,
                call: format!("{SIGNED_IN} {id}"),
                asked_ms: now_ms,
            };
            Some(StoredRequest::signed_in(asked, &what))
        }
    };
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        forget_awaited(step, thread, whose)?;
        match &request {
            Some(request) => save(step, request),
            None => Ok(()),
        }
    })?;
    if let Some(request) = &request {
        delivers(&mut core.view(), request);
    }
    Ok(())
}
