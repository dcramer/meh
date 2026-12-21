use crate::{
    desk::{Desk, Refused, Session},
    gateway::Gateway,
    update::Updates,
    way::Way,
};
use meh_link::{
    api::{
        ErrorCode, Linked, Moved, Order, Report, Reports, THREADS_AT_ONCE, What, mcp::Links, order,
    },
    client::{Client, ClientError},
};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::mpsc;

const HEARTBEAT: Duration = Duration::from_secs(15);
const SLOWEST_RETRY: Duration = Duration::from_secs(30);
const REMOVED_RETRY: Duration = Duration::from_secs(10 * 60);
const SUSPENDED_RETRY: Duration = Duration::from_secs(10);
const BATCH: usize = 100;

async fn batch(reports: &mut mpsc::Receiver<Report>) -> Option<Vec<Report>> {
    let mut batch = vec![];
    match tokio::time::timeout(HEARTBEAT, reports.recv()).await {
        Ok(None) => return None,
        Ok(first) => batch.extend(first),
        Err(_) => return Some(batch),
    }
    let is_large =
        |report: &Report| matches!(report, Report::Threads { .. } | Report::Hello { .. });
    while batch.len() < BATCH && !batch.last().is_some_and(is_large) {
        match reports.try_recv() {
            Ok(report) => batch.push(report),
            Err(_) => break,
        }
    }
    Some(batch)
}

async fn follow_orders(session: &Session, mut orders: mpsc::UnboundedReceiver<Order>) {
    while let Some(order) = orders.recv().await {
        session.take(order).await;
    }
}

pub async fn stay_here(gateway: Gateway, desk: Desk) {
    desk.reach_through(Way::Here(gateway.clone()));
    loop {
        let (link, orders) = gateway.link(gateway.id());
        let (session, mut reports) = desk.open(Some(THREADS_AT_ONCE));
        let report = async {
            while let Some(batch) = batch(&mut reports).await {
                match gateway.report(gateway.id(), link, batch) {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(error) => {
                        meh_telemetry::report!(error, "the gateway couldn't take a report");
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

pub async fn stay_linked(
    client: Client,
    desk: Desk,
    updates: Updates,
    found: impl Fn(Vec<String>) + Sync,
) -> Moved {
    desk.reach_through(Way::There(client.clone()));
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
                code: code @ (ErrorCode::NotPaired | ErrorCode::Suspended),
                message,
            }) => {
                if message != last_error {
                    tracing::warn!("the gateway refused this device: {message}");
                    last_error = message;
                }
                desk.was_refused(Some(Refused {
                    code,
                    message: last_error.clone(),
                }));
                desk.forget_lent();
                let again = match code {
                    ErrorCode::Suspended => SUSPENDED_RETRY,
                    _ => REMOVED_RETRY,
                };
                tokio::time::sleep(again).await;
                continue;
            }
            Err(ClientError::Moved(to)) => return *to,
            Err(error) => error.to_string(),
        };
        desk.was_refused(None);
        if linked {
            wait = Duration::from_secs(1);
        }
        if linked || error != last_error {
            tracing::warn!("exception.message" = %error, "lost the gateway, trying again");
            last_error = error;
        }
        if linked {
            meh_telemetry::happened("lose the gateway").tell();
        }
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
    let mut stream = client.stream::<Value>(&Links::OURS.path()).await?;
    let unreadable = |error: serde_json::Error| ClientError::Unreadable(error.to_string());
    let Linked {
        link,
        threads_at_once,
    } = serde_json::from_value(stream.next().await?).map_err(unreadable)?;
    *linked = true;
    desk.was_refused(None);
    updates.reached_gateway();
    tracing::info!("linked to the gateway");
    meh_telemetry::happened("reach the gateway").tell();
    let (session, mut reports) = desk.open(threads_at_once);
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
                    if let What::Moved(order::Moved { to }) = order.what {
                        return Err(ClientError::Moved(to));
                    }
                    if let What::State(order::State { state }) = &order.what
                        && let Some(addresses) = client.learn(state)
                    {
                        found(addresses);
                    }
                    session.take(order).await;
                }
                Err(_) => session.refuse(&order).await,
            }
        }
    };
    tokio::select! {
        result = report => result,
        result = follow => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::load::Load;

    #[tokio::test]
    async fn a_part_of_the_threads_is_the_last_of_its_request() {
        let (out, mut reports) = mpsc::channel(8);
        let load = || Report::Load {
            load: Load::default(),
        };
        let part = || Report::Threads {
            threads: Default::default(),
            there: Default::default(),
        };
        for report in [load(), part(), part(), load(), load()] {
            out.send(report).await.unwrap();
        }
        drop(out);
        let mut sizes = vec![];
        while let Some(batch) = batch(&mut reports).await {
            sizes.push(batch.len());
        }
        assert_eq!(sizes, [2, 1, 2]);
    }
}
