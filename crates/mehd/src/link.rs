//! Keeps this worker connected to a gateway: one in this process, or one it dials
//! (GW3). Workers never listen.

use crate::{
    desk::{Desk, Session},
    gateway::Gateway,
    update::Updates,
};
use meh_link::{
    api::{Linked, Moved, Order, Report, Reports, What},
    client::{Client, ClientError},
};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::mpsc;

/// Gateways drop a worker that says nothing for three of these.
const HEARTBEAT: Duration = Duration::from_secs(15);
const SLOWEST_RETRY: Duration = Duration::from_secs(30);
/// A removed computer stays removed. This is for a gateway that was put back from a backup.
const REMOVED_RETRY: Duration = Duration::from_secs(10 * 60);
const BATCH: usize = 100;

/// Wait for something to report, then take whatever else is ready. Empty after a
/// quiet while, which tells the gateway this worker is still there. `None` when
/// the session is over.
async fn batch(reports: &mut mpsc::Receiver<Report>) -> Option<Vec<Report>> {
    let mut batch = vec![];
    match tokio::time::timeout(HEARTBEAT, reports.recv_many(&mut batch, BATCH)).await {
        Ok(0) => None,
        Ok(_) | Err(_) => Some(batch),
    }
}

async fn follow_orders(session: &Session, mut orders: mpsc::UnboundedReceiver<Order>) {
    while let Some(order) = orders.recv().await {
        session.take(order).await;
    }
}

/// Serve the gateway in this same process, for as long as it runs.
pub async fn stay_here(gateway: Gateway, desk: Desk) {
    loop {
        let (link, orders) = gateway.link(gateway.id());
        let (session, mut reports) = desk.open();
        let report = async {
            while let Some(batch) = batch(&mut reports).await {
                match gateway.report(gateway.id(), link, batch) {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(error) => {
                        tracing::error!("exception.message" = %error, "the gateway couldn't take a report");
                        return;
                    }
                }
            }
        };
        tokio::select! {
            () = report => {}
            () = follow_orders(&session, orders) => {}
        }
        gateway.unlink(gateway.id(), link);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Dial a gateway, and again whenever the link is lost, until another computer is the
/// gateway. `found` is told where this one can be reached, when that changes.
pub async fn stay_linked(
    client: Client,
    desk: Desk,
    updates: Updates,
    found: impl Fn(Vec<String>) + Sync,
) -> Moved {
    let mut wait = Duration::from_secs(1);
    let mut last_error = String::new();
    loop {
        let mut linked = false;
        let ended = link(&client, &desk, &updates, &found, &mut linked).await;
        if linked
            || matches!(
                ended,
                Err(ClientError::Refused { .. } | ClientError::Moved(_))
            )
        {
            updates.reached_gateway();
        }
        let error = match ended {
            Ok(()) => "the link was replaced".to_owned(),
            Err(ClientError::Refused {
                status: 403,
                message,
            }) => {
                tracing::warn!("the gateway refused this computer: {message}");
                tokio::time::sleep(REMOVED_RETRY).await;
                continue;
            }
            Err(ClientError::Moved(to)) => return *to,
            Err(error) => error.to_string(),
        };
        if linked {
            wait = Duration::from_secs(1);
        }
        // Said once, not every few seconds all night.
        if linked || error != last_error {
            tracing::warn!("exception.message" = %error, "lost the gateway, trying again");
            last_error = error;
        }
        // Spread out, so a gateway coming back isn't hit by everyone at once.
        tokio::time::sleep(wait.mul_f32(rand::random_range(0.5..1.0))).await;
        wait = (wait * 2).min(SLOWEST_RETRY);
    }
}

async fn link(
    client: &Client,
    desk: &Desk,
    updates: &Updates,
    found: &(impl Fn(Vec<String>) + Sync),
    linked: &mut bool,
) -> Result<(), ClientError> {
    let mut stream = client.stream::<Value>("/link/orders").await?;
    let unreadable = |error: serde_json::Error| ClientError::Unreadable(error.to_string());
    let Linked { link, release } =
        serde_json::from_value(stream.next().await?).map_err(unreadable)?;
    *linked = true;
    updates.reached_gateway();
    if let Ok(version) = release.parse() {
        updates.want(version);
    }
    tracing::info!("linked to the gateway");
    let (session, mut reports) = desk.open();
    let report = async {
        while let Some(reports) = batch(&mut reports).await {
            if !client
                .post::<bool>("/link/reports", &Reports { link, reports })
                .await?
            {
                break;
            }
        }
        Ok(())
    };
    let follow = async {
        loop {
            let order = stream.next().await?;
            match serde_json::from_value::<Order>(order.clone()) {
                Ok(order) => {
                    if let What::Moved { to } = order.what {
                        return Err(ClientError::Moved(to));
                    }
                    if let What::State { state } = &order.what
                        && let Some(addresses) = client.learn(state)
                    {
                        found(addresses);
                    }
                    session.take(order).await;
                }
                // From a newer gateway. Saying so beats leaving it waiting (ON6).
                Err(_) => session.refuse(&order).await,
            }
        }
    };
    tokio::select! {
        result = report => result,
        result = follow => result,
    }
}
