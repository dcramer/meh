use crate::gateway_transfer::refusal;
use meh_daemon_common::formatting;
use meh_gateway::{Gateway, GatewayError};
use meh_link::{
    api::{Moved, worker_commands},
    client::can_reach,
};
use meh_proto::id::DeviceId;
use std::{future::Future, time::Duration};

const ASK: Duration = Duration::from_secs(5);

async fn join_all<T: Send + 'static>(
    asked: impl IntoIterator<Item = impl Future<Output = T> + Send + 'static>,
) -> Vec<T> {
    let asked: Vec<_> = asked.into_iter().map(tokio::spawn).collect();
    let mut answers = vec![];
    for answer in asked {
        answers.extend(answer.await);
    }
    answers
}

pub(super) async fn check_all_devices(
    gateway: &Gateway,
    app: DeviceId,
    own: &str,
    new: &Moved,
) -> Result<(), GatewayError> {
    let (reaches, cut_off) = tokio::join!(
        can_reach(&new.addresses),
        unreachable_from(gateway, app, new)
    );
    if !reaches {
        let at = new.addresses.join(" or ");
        return Err(refusal(format!("{own} can't reach {} at {at}", new.name)));
    }
    if !cut_off.is_empty() {
        let what_helps = match gateway.is_shut_in_wsl(new.gateway) {
            true => {
                "It's in WSL, where only its own PC can connect to it. Install Tailscale in it first"
            }
            false => "Put them on the same network, or remove what you don't use anymore",
        };
        let cut_off = formatting::join_list(&cut_off);
        return Err(refusal(format!(
            "{cut_off} can't reach {}. {what_helps}",
            new.name
        )));
    }
    Ok(())
}

async fn unreachable_from(gateway: &Gateway, app: DeviceId, new: &Moved) -> Vec<String> {
    let mut others = gateway.other_workers();
    others.retain(|(worker, _)| *worker != new.gateway);
    let asked = others.into_iter().map(|(worker, name)| {
        let (gateway, new) = (gateway.clone(), new.clone());
        async move {
            let asked = new.addresses.into_iter().map(|address| {
                let (gateway, addresses) = (gateway.clone(), vec![address]);
                async move {
                    let command = worker_commands::CanReach { addresses };
                    gateway.ask_worker(app, worker, command, ASK).await.ok()
                }
            });
            let answers = join_all(asked).await;
            if answers.contains(&Some(true)) {
                return None;
            }
            if answers.contains(&None) {
                tracing::warn!("{name} didn't say if it can reach {}", new.name);
                return None;
            }
            Some(name)
        }
    });
    join_all(asked).await.into_iter().flatten().collect()
}

pub(super) async fn reachable(addresses: &[String]) -> Vec<String> {
    let tried = addresses.iter().cloned().map(|address| async move {
        let answers = can_reach(std::slice::from_ref(&address)).await;
        answers.then_some(address)
    });
    join_all(tried).await.into_iter().flatten().collect()
}

pub(super) async fn order_by_reachable(addresses: Vec<String>) -> Vec<String> {
    let tried = addresses.into_iter().map(|address| async move {
        let answers = can_reach(std::slice::from_ref(&address)).await;
        (address, answers)
    });
    let (near, far): (Vec<_>, Vec<_>) = join_all(tried).await.into_iter().partition(|it| it.1);
    near.into_iter().chain(far).map(|(it, _)| it).collect()
}
