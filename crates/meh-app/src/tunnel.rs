//! Carries a computer's link to the gateway over SSH, for one that can't reach it
//! itself (GW22, AD2). Uses your own `ssh`, so your keys and hosts work as they do in a
//! terminal.

use meh_client::link::Link;
use meh_link::api::DEFAULT_PORT;
use std::{collections::BTreeMap, process::Stdio, time::Duration};
use tokio::{process::Command, runtime::Handle, task::JoinHandle};

pub struct Tunnels {
    runtime: Handle,
    /// With the address each one leads to.
    open: BTreeMap<String, (String, JoinHandle<()>)>,
}

impl Drop for Tunnels {
    fn drop(&mut self) {
        self.open.values().for_each(|(_, task)| task.abort());
    }
}

impl Tunnels {
    pub fn new(runtime: Handle) -> Self {
        Self {
            runtime,
            open: BTreeMap::new(),
        }
    }

    /// Keep exactly these open.
    pub fn keep(&mut self, hosts: &[String], link: Option<&Link>) {
        let Some(gateway) = link.and_then(Link::address) else {
            return;
        };
        self.open.retain(|host, (to, task)| {
            let wanted = hosts.contains(host) && *to == gateway;
            if !wanted {
                task.abort();
            }
            wanted
        });
        for host in hosts {
            if !self.open.contains_key(host) {
                let task = self.runtime.spawn(carry(host.clone(), gateway.clone()));
                self.open.insert(host.clone(), (gateway.clone(), task));
            }
        }
    }
}

/// A host can't be read as one of ssh's options.
pub fn is_host(host: &str) -> bool {
    !host.is_empty() && !host.starts_with('-') && !host.contains(char::is_whitespace)
}

/// Run there for as long as the link is up. Its input ends when this app does, even in a
/// crash. Then it ends the SSH session it's in: ssh by itself would stay behind for as long
/// as the computer uses the link, and keep the port.
const HOLD: &str = "exec sh -c 'cat > /dev/null; kill $PPID'";

fn arguments(host: &str, gateway: &str) -> Vec<String> {
    let forward = format!("127.0.0.1:{DEFAULT_PORT}:{gateway}");
    [
        "-T",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "BatchMode=yes",
        "-o",
        "ServerAliveInterval=15",
        "-R",
        &forward,
        "--",
        host,
        HOLD,
    ]
    .map(str::to_owned)
    .into()
}

/// Until it's dropped. SSH comes back by itself after a network change or a sleep.
async fn carry(host: String, gateway: String) {
    let mut wait = Duration::from_secs(2);
    loop {
        let started = std::time::Instant::now();
        let mut ssh = std::process::Command::new("ssh");
        meh_client::without_window(&mut ssh);
        let mut ssh = Command::from(ssh);
        ssh.args(arguments(&host, &gateway))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .kill_on_drop(true);
        let run = async {
            let mut ssh = ssh.spawn()?;
            // Waiting would close it.
            let _open = ssh.stdin.take();
            ssh.wait().await
        };
        match run.await {
            Ok(status) => tracing::warn!("process.exit.code" = status.code(), "ssh ended"),
            Err(error) => tracing::error!("exception.message" = %error, "couldn't run ssh"),
        }
        if started.elapsed() > Duration::from_secs(60) {
            wait = Duration::from_secs(2);
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(120));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI has one of its own.
    use std::prelude::v1::test;

    #[test]
    fn a_host_is_never_an_option() {
        assert!(is_host("dana@cloud-01"));
        for bad in ["", "-oProxyCommand=x", "a b"] {
            assert!(!is_host(bad), "{bad}");
        }
        let arguments = arguments("cloud-01", "192.168.1.24:7433");
        assert_eq!(arguments[arguments.len() - 3..], ["--", "cloud-01", HOLD]);
        assert!(arguments.contains(&"127.0.0.1:7433:192.168.1.24:7433".to_owned()));
    }
}
