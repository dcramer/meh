use super::{LocalDevice, NO_GATEWAY};
use crate::{panels::preview::nothing_listens, runner::LOCALHOST};
use meh_daemon_common::formatting::error_string;
use meh_link::api::gateway_rpc::ConnectToPort;
use std::time::Duration;
use tokio::{net::TcpStream, time::timeout};

const CONNECTS_WITHIN: Duration = Duration::from_secs(10);
const IN_A_SANDBOX: &str = "pages in a sandbox only open in meh";

impl LocalDevice {
    pub(super) async fn connect_to_port(&self, asked: ConnectToPort) -> Result<(), String> {
        let ConnectToPort { thread, port, to } = asked;
        if self.0.worker.is_sandboxed(thread).map_err(error_string)? {
            return Err(IN_A_SANDBOX.to_owned());
        }
        let gateway_client = self.gateway_client().ok_or(NO_GATEWAY)?;
        let connects = timeout(CONNECTS_WITHIN, TcpStream::connect((LOCALHOST, port))).await;
        let Ok(Ok(server)) = connects else {
            return Err(nothing_listens(port));
        };
        let _ = server.set_nodelay(true);
        tokio::spawn(async move {
            match gateway_client.join_tunnel(&to).await {
                Ok(tunnel) => drop(tunnel.copy_with(server).await),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "a connection to a port broke off");
                }
            }
        });
        Ok(())
    }
}
