#![expect(clippy::disallowed_methods, reason = "its page shows each step")]

use crate::update_retry::{Stuck, UpdateRetry};
use meh_client::link::{Asked, Link};
use meh_link::{
    api::{
        Index, Moved,
        gateway_migration::{CheckGateway, ExpectGateway, JoinGateway, MoveGateway, MoveOut},
        members::MakeCode,
    },
    client::{ClientError, Paired, can_reach},
    keys::DeviceKey,
    release::Version,
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Duration};
use tokio::runtime::Handle;

pub fn move_gateway(link: &Link, to: DeviceId, name: String) -> Asked<Moved> {
    let own = link.clone();
    link.run(async move {
        let there = own.ask(CheckGateway { device: to }).await?;
        if !can_reach(&there.addresses).await {
            let at = there.addresses.join(" or ");
            let message = format!("this app can't reach {name} at {at}, so nothing changed");
            return Err(ClientError::GaveUp(message));
        }
        own.tell(MoveGateway { to }).await
    })
}

pub fn move_out(
    link: &Link,
    there: Paired,
    key: DeviceKey,
    catches_up: UpdateRetry,
) -> Asked<Moved> {
    let old = link.clone();
    link.run(async move {
        let new = Link::new(there, key, Handle::current())?;
        let both = [old.clone(), new.clone()];
        let hand_over = || hand_over(&old, &new);
        catches_up.until_done(both, hand_over).await
    })
}

pub fn become_worker(
    link: &Link,
    there: Paired,
    key: DeviceKey,
    catches_up: UpdateRetry,
) -> Asked<DeviceId> {
    let old = link.clone();
    link.run(async move {
        let new = Link::new(there, key, Handle::current())?;
        let both = [old.clone(), new.clone()];
        let step_in = || step_in(&old, &new);
        catches_up.until_done(both, step_in).await
    })
}

pub fn let_join(
    link: &Link,
    there: Paired,
    key: DeviceKey,
    catches_up: UpdateRetry,
) -> Asked<DeviceId> {
    let new = link.clone();
    link.run(async move {
        let old = Link::new(there, key, Handle::current())?;
        let both = [old.clone(), new.clone()];
        let step_in = || step_in(&old, &new);
        catches_up.until_done(both, step_in).await
    })
}

async fn step_in(old: &Link, new: &Link) -> Result<DeviceId, Stuck> {
    let code = new.tell(MakeCode { kind: None }).await;
    let code = code.map_err(|error| didnt_move(error, new.paired()))?;
    let mut addresses = new.paired().addresses.clone();
    addresses.extend(code.addresses);
    let mut known = BTreeSet::new();
    addresses.retain(|address| known.insert(address.clone()));
    let ask = JoinGateway {
        gateway: new.paired().gateway,
        addresses,
        code: code.code,
    };
    let joined = old.tell(ask).await;
    let joined = joined.map_err(|error| didnt_move(error, old.paired()))?;
    for wait in WAITS {
        let index = new.index().await;
        let is_there = |index: Index| index.device(joined).is_online();
        if index.is_ok_and(is_there) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
    Ok(joined)
}

const WAITS: [u64; 5] = [0, 1, 2, 5, 10];

fn didnt_move(error: ClientError, at: &Paired) -> Stuck {
    let name = at.gateway_name.clone();
    let message = match error {
        ClientError::OlderGateway { .. } => {
            let gateway = at.gateway;
            return Stuck::Older { gateway, name };
        }
        ClientError::Unreachable { address } => {
            format!("this app can't reach {name} at {address}")
        }
        ClientError::Lost => format!("the connection to {name} was lost"),
        error => return error.into(),
    };
    ClientError::GaveUp(message).into()
}

async fn release_of(link: &Link) -> Result<Option<Version>, Stuck> {
    let index = link.index().await;
    let index = index.map_err(|error| didnt_move(error, link.paired()))?;
    let own = index.workers.get(&link.paired().gateway);
    Ok(own.and_then(|own| own.update.release.parse().ok()))
}

async fn hand_over(old: &Link, new: &Link) -> Result<Moved, Stuck> {
    let (from, there) = (old.paired(), new.paired());
    if release_of(new).await? < release_of(old).await? {
        return Err(Stuck::Older {
            gateway: there.gateway,
            name: there.gateway_name.clone(),
        });
    }
    let from_it = ExpectGateway { from: from.gateway };
    let expected = new.tell(from_it).await;
    let expected = expected.map_err(|error| didnt_move(error, there))?;
    let to = expected.to.gateway;
    match old.tell(MoveOut { expected }).await {
        Err(ClientError::Moved(moved)) if moved.gateway == to => Ok(*moved),
        Err(error @ (ClientError::Lost | ClientError::Unreachable { .. })) => {
            match who_is_it_now(old).await? {
                Some(moved) if moved.gateway == to => Ok(moved),
                _ => Err(didnt_move(error, from)),
            }
        }
        moved => moved.map_err(|error| didnt_move(error, from)),
    }
}

async fn who_is_it_now(old: &Link) -> Result<Option<Moved>, ClientError> {
    for wait in WAITS {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        match old.index().await {
            Ok(_) => return Ok(None),
            Err(ClientError::Moved(moved)) => return Ok(Some(*moved)),
            Err(_) => {}
        }
    }
    Err(ClientError::Lost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{api::ErrorCode, pairing::Bytes};

    fn maximus() -> Paired {
        Paired {
            device: DeviceId::made_at(1),
            gateway: DeviceId::made_at(2),
            gateway_key: DeviceKey::generate().public(),
            gateway_name: "maximus".into(),
            addresses: vec![],
            certificate: Bytes(vec![]),
        }
    }

    #[test]
    fn a_move_that_didnt_happen_says_which_end_stopped_it() {
        let at = maximus();
        let said = |error| ClientError::from(didnt_move(error, &at)).to_string();
        let gateway = at.gateway_name.clone();
        let old = ClientError::OlderGateway { gateway };
        assert!(said(old).starts_with("maximus has an older mehd"));
        let address = "10.9.0.2:7433".to_owned();
        assert_eq!(
            said(ClientError::Unreachable { address }),
            "this app can't reach maximus at 10.9.0.2:7433"
        );
        let busy = ClientError::Refused {
            code: ErrorCode::Refused,
            message: "atlas is running a thread".into(),
        };
        assert_eq!(said(busy), "atlas is running a thread");
    }
}
