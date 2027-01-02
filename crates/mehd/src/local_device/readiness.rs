use super::LocalDevice;
use crate::gateway_client::GatewayClient;
use meh_link::rpc::{RpcError, RpcErrorKind};
use std::time::Duration;
use tokio::{
    sync::watch,
    time::{Instant, timeout_at},
};

const READY_WITHIN: Duration = Duration::from_secs(30);
const STARTING: &str = "meh is still starting. Try again in a moment";
const RESTARTING: &str = "meh is restarting. Try again in a moment";

#[derive(Clone)]
enum Phase {
    Starting { deadline: Instant },
    Refused(String),
    Stopping,
    Ready,
}

impl Phase {
    fn starting() -> Self {
        let deadline = Instant::now() + READY_WITHIN;
        Self::Starting { deadline }
    }
}

pub(super) struct GatewayReadiness(watch::Sender<Phase>);

impl GatewayReadiness {
    pub(super) fn starting() -> Self {
        Self(watch::Sender::new(Phase::starting()))
    }

    fn change(&self, to: Phase) {
        self.0.send_if_modified(|phase| {
            let is_running = !matches!(phase, Phase::Stopping);
            if is_running {
                *phase = to;
            }
            is_running
        });
    }

    pub(super) fn set_ready(&self) {
        self.change(Phase::Ready);
    }

    pub(super) fn set_refused(&self, why: Option<String>) {
        match why {
            Some(why) => self.change(Phase::Refused(why)),
            None if matches!(*self.0.borrow(), Phase::Refused(_)) => {
                self.change(Phase::starting());
            }
            None => {}
        }
    }
}

fn unreachable(why: impl Into<String>) -> RpcError {
    RpcError::new(RpcErrorKind::Unreachable, why)
}

impl LocalDevice {
    pub fn set_stopping(&self) {
        self.0.readiness.change(Phase::Stopping);
    }

    #[cfg(test)]
    pub fn set_ready_for_test(&self) {
        self.0.readiness.set_ready();
    }

    pub async fn until_ready(&self) -> Result<(), RpcError> {
        let mut phases = self.0.readiness.0.subscribe();
        loop {
            let phase = phases.borrow_and_update().clone();
            let deadline = match phase {
                Phase::Ready => return Ok(()),
                Phase::Refused(why) => return Err(unreachable(why)),
                Phase::Stopping => return Err(unreachable(RESTARTING)),
                Phase::Starting { deadline } => deadline,
            };
            if timeout_at(deadline, phases.changed()).await.is_err() {
                return Err(match self.gateway_client() {
                    Some(GatewayClient::Remote(_)) => Self::gateway_unreachable(),
                    Some(GatewayClient::Local(_)) | None => unreachable(STARTING),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::AskToRun,
        local_device::{Refused, tests::with_a_thread},
        runner::{CallContext, HostCall},
        test_worker,
        tools::Tools,
    };
    use meh_link::{
        api::{ErrorCode, gateway_rpc::Lend},
        shared::State,
    };
    use meh_proto::id::ThreadId;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use tokio::time::timeout;

    const SOON: Duration = Duration::from_secs(1);

    async fn runs_gh(device: &LocalDevice, thread: ThreadId) -> Result<(), String> {
        let asked = AskToRun {
            name: "gh".to_owned(),
            ..AskToRun::default()
        };
        device.run_command(thread, asked).await.map(drop)
    }

    async fn calls(tools: &Arc<Tools>, thread: ThreadId, name: &str, with: Value) -> Value {
        let context = CallContext::default();
        tools.call(thread, context, name.to_owned(), with).await
    }

    fn suspended() -> Refused {
        Refused {
            code: ErrorCode::Suspended,
            message: "this device is suspended".to_owned(),
        }
    }

    fn becomes_ready(device: &LocalDevice) {
        device.set_state(State::default());
        device.set_lent_keys(Lend::nothing());
        device.lets_threads_start();
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_is_only_removed_once_the_gateway_said_what_there_is() {
        let folder = meh_testing::TestDir::new();
        let device = test_worker::local_device(&folder);
        let thread = with_a_thread(&device, &folder).await;
        let mut early = Box::pin(runs_gh(&device, thread));
        let waits = timeout(SOON, early.as_mut()).await;
        assert!(waits.is_err(), "{waits:?}");
        becomes_ready(&device);
        let removed = Err("gh was removed from meh".to_owned());
        assert_eq!(timeout(SOON, early).await.unwrap(), removed);
        let later = timeout(SOON, runs_gh(&device, thread)).await;
        assert_eq!(later.unwrap(), removed);
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_gateway_it_waits_once_and_says_so() {
        let folder = meh_testing::TestDir::new();
        let device = test_worker::local_device(&folder);
        let thread = with_a_thread(&device, &folder).await;
        let (tools, began) = (Tools::new(), Instant::now());
        tools.connect(device.clone());
        for (name, with) in [
            ("user_notify", json!({"message": "Hi"})),
            ("wait", json!({"deadline": "5m"})),
            (
                "thread_suggest",
                json!({"title": "A", "prompt": "B", "why": "C", "subthread": true}),
            ),
            ("file_show", json!({"files": ["README.md"]})),
        ] {
            let said = calls(&tools, thread, name, with).await;
            assert_ne!(said["content"][0]["text"], STARTING, "{name}");
        }
        assert!(began.elapsed() < READY_WITHIN, "they need no gateway");

        assert_eq!(runs_gh(&device, thread).await, Err(STARTING.to_owned()));
        assert!(began.elapsed() >= READY_WITHIN);
        let (tool, wait, server) = timeout(SOON, async {
            let tool = calls(&tools, thread, "thread_start", json!({"prompt": "Hi"})).await;
            let wait = calls(&tools, thread, "wait", json!({"on": ["checks"]})).await;
            let (name, method) = ("acme".to_owned(), "tools/list".to_owned());
            let context = CallContext::default();
            let server = tools.ask_server(thread, context, name, method, json!({}));
            (tool, wait, server.await.unwrap_err().message)
        })
        .await
        .expect("only the first ones wait");
        assert_eq!(tool["content"][0]["text"], STARTING);
        assert_eq!(wait["content"][0]["text"], STARTING);
        assert_eq!(server, STARTING);

        becomes_ready(&device);
        assert_eq!(device.until_ready().await, Ok(()), "it's never too late");
    }

    #[tokio::test(start_paused = true)]
    async fn who_waits_hears_at_once_that_the_gateway_refused_or_meh_stops() {
        let folder = meh_testing::TestDir::new();
        let device = test_worker::local_device(&folder);
        let mut waits = Box::pin(device.until_ready());
        assert!(timeout(SOON, waits.as_mut()).await.is_err());
        device.was_refused(Some(suspended()));
        let refused = timeout(SOON, waits).await.unwrap();
        assert_eq!(refused.unwrap_err().words, "this device is suspended");

        tokio::time::advance(READY_WITHIN).await;
        device.was_refused(None);
        let mut waits = Box::pin(device.until_ready());
        let again = timeout(SOON, waits.as_mut()).await;
        assert!(again.is_err(), "it has as long as at the start: {again:?}");
        becomes_ready(&device);
        assert_eq!(timeout(SOON, waits).await.unwrap(), Ok(()));
        device.was_refused(None);
        assert_eq!(device.until_ready().await, Ok(()), "it only lost its link");

        device.was_refused(Some(suspended()));
        device.clear_lent_keys();
        let refused = device.until_ready().await;
        assert_eq!(refused.unwrap_err().words, "this device is suspended");
        device.was_refused(None);
        let mut waits = Box::pin(device.until_ready());
        assert!(timeout(SOON, waits.as_mut()).await.is_err(), "no keys yet");
        device.set_stopping();
        let stopped = timeout(SOON, waits).await.unwrap();
        assert_eq!(stopped.unwrap_err().words, RESTARTING);
    }
}
