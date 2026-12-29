mod legacy_gateway;

use crate::{
    gateway_client::GatewayClient,
    local_device::{LocalDevice, Refused, Session},
};
use legacy_gateway::{LegacyGateway, normalize_order};
use meh_daemon_common::update::Updater;
use meh_gateway::{Gateway, Orders};
use meh_link::{
    api::{
        ErrorCode, GatewayEnvelope, GatewayRequest, Linked, Moved, Report, Reports,
        THREADS_AT_ONCE, gateway_rpc, mcp::Links,
    },
    client::{Client, ClientError, ReconnectBackoff},
};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, task::JoinSet};

const HEARTBEAT: Duration = Duration::from_secs(15);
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

fn is_hello(report: &Report) -> bool {
    matches!(report, Report::Hello { .. })
}

async fn follow_orders(session: Session, mut orders: mpsc::Receiver<GatewayEnvelope>) {
    while let Some(order) = orders.recv().await {
        session.handle_request(order).await;
    }
}

#[derive(Clone)]
pub struct Here {
    pub gateway: Gateway,
    pub local_device: LocalDevice,
    joined: Arc<Mutex<Option<(u64, Orders)>>>,
}

impl Here {
    pub fn joins(gateway: Gateway, local_device: LocalDevice) -> Self {
        local_device.set_gateway_client(GatewayClient::Local(gateway.clone()));
        let joined = gateway.link(gateway.id());
        Self {
            gateway,
            local_device,
            joined: Arc::new(Mutex::new(Some(joined))),
        }
    }

    fn link(&self) -> (u64, Orders) {
        let joined = self.joined.lock().unwrap().take();
        joined.unwrap_or_else(|| self.gateway.link(self.gateway.id()))
    }
}

pub async fn stay_here(here: Here) {
    let (gateway, local_device) = (&here.gateway, &here.local_device);
    let mut patience = ReconnectBackoff::of_a_device();
    loop {
        let (link, orders) = here.link();
        patience.connected();
        let (session, mut reports) = local_device.open(Some(THREADS_AT_ONCE)).await;
        let mut following = JoinSet::new();
        following.spawn(follow_orders(session.clone(), orders));
        let report = async {
            while let Some(batch) = batch(&mut reports).await {
                let says_hello = batch.iter().any(is_hello);
                match gateway.report(gateway.id(), link, batch) {
                    Ok(true) if says_hello => session.was_heard(),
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
            _ = following.join_next() => {}
        }
        gateway.unlink(gateway.id(), link);
        patience.rests().await;
    }
}

fn is_what_any_build_would_hear(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::Moved(_)
            | ClientError::Refused {
                code: ErrorCode::NotPaired | ErrorCode::Suspended,
                ..
            }
    )
}

pub async fn stay_linked(
    client: Client,
    local_device: LocalDevice,
    updates: Updater,
    found: impl Fn(Vec<String>) + Sync,
) -> Moved {
    local_device.set_gateway_client(GatewayClient::Remote(client.clone()));
    let mut patience = ReconnectBackoff::of_a_device();
    let mut last_error = String::new();
    loop {
        let mut linked = false;
        let ended = link(
            &client,
            &local_device,
            &updates,
            &found,
            (&mut linked, &mut patience),
        )
        .await;
        if ended.as_ref().is_err_and(is_what_any_build_would_hear) {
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
                local_device.was_refused(Some(Refused {
                    code,
                    message: last_error.clone(),
                }));
                local_device.clear_lent_keys();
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
        local_device.was_refused(None);
        if linked || error != last_error {
            tracing::warn!("exception.message" = %error, "lost the gateway, trying again");
            last_error = error;
        }
        if linked {
            meh_telemetry::event("lose the gateway").tell();
        }
        patience.rests().await;
    }
}

async fn link(
    client: &Client,
    local_device: &LocalDevice,
    updates: &Updater,
    found: &(impl Fn(Vec<String>) + Sync),
    (linked, patience): (&mut bool, &mut ReconnectBackoff),
) -> Result<(), ClientError> {
    let mut stream = client.stream::<Value>(&Links::OURS.path()).await?;
    let unreadable = |error: serde_json::Error| ClientError::Unreadable(error.to_string());
    let handshake: Linked = serde_json::from_value(stream.next().await?).map_err(unreadable)?;
    let mut legacy = LegacyGateway::for_link(&handshake);
    let Linked {
        link,
        threads_at_once,
        knows_chats,
    } = handshake;
    *linked = true;
    patience.connected();
    local_device.was_refused(None);
    tracing::info!("linked to the gateway");
    meh_telemetry::event("reach the gateway").tell();
    let (session, mut reports) = local_device.open(threads_at_once).await;
    let report = async {
        while let Some(mut reports) = batch(&mut reports).await {
            if let Some(legacy) = &mut legacy {
                let state = local_device.state();
                for report in &mut reports {
                    legacy.report_as_known(&state, report);
                }
            }
            let says_hello = reports.iter().any(is_hello);
            if !client
                .post::<bool>("/link/reports", &Reports { link, reports })
                .await?
            {
                break;
            }
            updates.reached_gateway();
            if says_hello {
                session.was_heard();
            }
        }
        Ok(())
    };
    let follow = async {
        loop {
            let order = stream.next().await?;
            match serde_json::from_value::<GatewayEnvelope>(order.clone()) {
                Ok(mut order) => {
                    if !knows_chats {
                        normalize_order(&local_device.state(), &mut order.what);
                    }
                    if let GatewayRequest::Moved(gateway_rpc::Moved { to }) = order.what {
                        return Err(ClientError::Moved(to));
                    }
                    if let GatewayRequest::State(gateway_rpc::State { state }) = &order.what
                        && let Some(addresses) = client.learn(state)
                    {
                        found(addresses);
                    }
                    session.handle_request(order).await;
                }
                Err(_) => session.reject_unknown_request(&order).await,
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
    use meh_link::system_load::SystemLoad;

    #[test]
    fn a_gateway_that_cant_read_a_new_build_doesnt_prove_it() {
        let refused = |code| ClientError::Refused {
            code,
            message: String::new(),
        };
        for code in [ErrorCode::NotPaired, ErrorCode::Suspended] {
            assert!(is_what_any_build_would_hear(&refused(code)), "{code:?}");
        }
        for code in [
            ErrorCode::Unreadable,
            ErrorCode::UnknownRequest,
            ErrorCode::TooOld,
            ErrorCode::Busy,
        ] {
            assert!(!is_what_any_build_would_hear(&refused(code)), "{code:?}");
        }
        assert!(!is_what_any_build_would_hear(&ClientError::Lost));
    }

    #[tokio::test]
    async fn a_part_of_the_threads_is_the_last_of_its_request() {
        let (out, mut reports) = mpsc::channel(8);
        let load = || Report::Load {
            load: SystemLoad::default(),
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
