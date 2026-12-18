use meh_client::link::Link;
use meh_desktop::prefs::Prefs;
use meh_link::api::DEFAULT_PORT;
use std::{collections::BTreeMap, process::Stdio, time::Duration};
use tokio::{process::Command, runtime::Handle, task::JoinHandle};

pub struct Tunnels {
    runtime: Handle,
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

    pub fn keep(&mut self, prefs: &Prefs, link: Option<&Link>) {
        let Some(gateway) = link.and_then(Link::address) else {
            return;
        };
        let ours = prefs.tunnels.iter().map(|host| (host, &gateway));
        let others = prefs.other_tunnels.iter();
        let wanted: BTreeMap<_, _> = others
            .map(|tunnel| (&tunnel.host, &tunnel.address))
            .chain(ours)
            .collect();
        self.open.retain(|host, (to, task)| {
            let wanted = wanted.get(host).is_some_and(|gateway| *gateway == to);
            if !wanted {
                task.abort();
            }
            wanted
        });
        for (host, gateway) in wanted {
            if !self.open.contains_key(host) {
                let task = self.runtime.spawn(carry(host.clone(), gateway.clone()));
                self.open.insert(host.clone(), (gateway.clone(), task));
            }
        }
    }
}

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

async fn carry(host: String, gateway: String) {
    let mut wait = Duration::from_secs(2);
    loop {
        let started = std::time::Instant::now();
        let mut ssh = std::process::Command::new("ssh");
        meh_desktop::without_window(&mut ssh);
        let mut ssh = Command::from(ssh);
        ssh.args(arguments(&host, &gateway))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .kill_on_drop(true);
        let run = async {
            let mut ssh = ssh.spawn()?;
            let _open = ssh.stdin.take();
            ssh.wait().await
        };
        match run.await {
            Ok(status) => tracing::warn!("process.exit.code" = status.code(), "ssh ended"),
            Err(error) => meh_telemetry::report!(error, "couldn't run ssh"),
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
    use std::prelude::v1::test;

    #[test]
    fn a_host_is_never_an_option() {
        use meh_desktop::ssh::is_host;
        assert!(is_host("dana@cloud-01"));
        for bad in ["", "-oProxyCommand=x", "a b"] {
            assert!(!is_host(bad), "{bad}");
        }
        let arguments = arguments("cloud-01", "192.168.1.24:7433");
        assert_eq!(arguments[arguments.len() - 3..], ["--", "cloud-01", HOLD]);
        assert!(arguments.contains(&"127.0.0.1:7433:192.168.1.24:7433".to_owned()));
    }
}
