use super::{port_block, processes};
use crate::habitat::sandbox::layout::SandboxLayout;
use meh_daemon_common::{ports, private::write_atomically};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    net::{Ipv4Addr, TcpListener},
    ops::Range,
    path::PathBuf,
};

const PROXY_PORT_RANGE: Range<u16> = 10_000..20_000;
const MAX_BIND_ATTEMPTS: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacosSandboxState {
    #[serde(rename = "name")]
    pub sandbox_tag: String,
    #[serde(rename = "door")]
    pub proxy_port: u16,
}

fn state_file(layout: &SandboxLayout) -> PathBuf {
    layout.macos_state_file()
}

fn bind_loopback_port(port: u16) -> io::Result<TcpListener> {
    ports::kept_to_itself(TcpListener::bind((Ipv4Addr::LOCALHOST, port))?)
}

fn bind_random_proxy_port() -> io::Result<(u16, TcpListener)> {
    let candidates =
        std::iter::repeat_with(|| rand::random_range(PROXY_PORT_RANGE)).take(MAX_BIND_ATTEMPTS);
    candidates
        .filter(|port| port_block::is_port_free(*port))
        .find_map(|port| Some((port, bind_loopback_port(port).ok()?)))
        .ok_or_else(|| io::ErrorKind::AddrInUse.into())
}

impl MacosSandboxState {
    pub fn load(layout: &SandboxLayout) -> io::Result<Option<Self>> {
        match fs::read(state_file(layout)) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn save(self, layout: &SandboxLayout) -> io::Result<Self> {
        fs::create_dir_all(layout.isolation_dir())?;
        write_atomically(&state_file(layout), &serde_json::to_vec(&self)?, 0o600)?;
        Ok(self)
    }

    pub fn open_or_create(layout: &SandboxLayout) -> io::Result<(Self, TcpListener)> {
        let existing = Self::load(layout)?;
        if let Some(existing) = &existing {
            match bind_loopback_port(existing.proxy_port) {
                Ok(listener) => return Ok((existing.clone(), listener)),
                Err(error) if error.kind() != io::ErrorKind::AddrInUse => return Err(error),
                Err(error) => {
                    let running = processes::pids_with_tag(&existing.sandbox_tag)
                        .map_err(io::Error::other)?;
                    if !running.is_empty() {
                        return Err(error);
                    }
                }
            }
        }
        let new_tag = || {
            format!(
                "{}.{:032x}",
                processes::SANDBOX_TAG_PREFIX,
                rand::random::<u128>()
            )
        };
        let sandbox_tag = existing.map_or_else(new_tag, |existing| existing.sandbox_tag);
        let (proxy_port, listener) = bind_random_proxy_port()?;
        Ok((
            Self {
                sandbox_tag,
                proxy_port,
            }
            .save(layout)?,
            listener,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ThreadId;

    #[test]
    fn reuses_sandbox_tag_and_proxy_port_until_idle_port_is_busy() {
        let folder = meh_testing::TestDir::new();
        for dir in ["sandboxes", "rooms"] {
            let layout = SandboxLayout::for_thread(&folder.join(dir), ThreadId::made_at(1));
            let (state, listener) = MacosSandboxState::open_or_create(&layout).unwrap();
            drop(listener);
            let (reopened, listener) = MacosSandboxState::open_or_create(&layout).unwrap();
            assert_eq!(reopened, state);
            let (moved, _new) = MacosSandboxState::open_or_create(&layout).unwrap();
            assert_eq!(moved.sandbox_tag, state.sandbox_tag);
            assert_ne!(moved.proxy_port, state.proxy_port);
            drop(listener);
            assert_eq!(MacosSandboxState::load(&layout).unwrap(), Some(moved));
        }
    }
}
