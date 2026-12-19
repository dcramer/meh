use crate::hub::Hub;
use gpui_kit::{AssetSource, Result, SharedString, assets::AllAssets};
use meh_client::system::{System, device_icon};
use meh_link::shared::Where;
use meh_proto::{id::DeviceId, profile::Harness};
use std::borrow::Cow;

macro_rules! logos {
    ($($name:literal),* $(,)?) => {
        [$((
            concat!("icons/", $name, ".svg"),
            include_bytes!(concat!("../logos/", $name, ".svg")),
        )),*]
    };
}

const LOGOS: [(&str, &[u8]); 10] = logos![
    "agent-antigravity",
    "agent-claude",
    "agent-codex",
    "dot",
    "meh-face",
    "ring",
    "ring-later",
    "system-linux",
    "system-mac",
    "system-windows",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match LOGOS.iter().find(|(name, _)| *name == path) {
            Some((_, logo)) => Ok(Some(Cow::Borrowed(*logo))),
            None => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let logos = LOGOS.iter().filter(|(name, _)| name.starts_with(path));
        let mut all = AllAssets.list(path)?;
        all.extend(logos.map(|(name, _)| SharedString::from(*name)));
        Ok(all)
    }
}

pub fn agent(harness: Harness) -> &'static str {
    match harness {
        Harness::ClaudeCode => "agent-claude",
        Harness::Codex => "agent-codex",
        Harness::Antigravity => "agent-antigravity",
    }
}

pub fn place(hub: &Hub, on: &Where) -> &'static str {
    match on {
        Where::Anywhere => "globe",
        Where::Tag { .. } => "tag",
        Where::Computer { id } => device(hub, *id),
    }
}

pub fn device(hub: &Hub, id: DeviceId) -> &'static str {
    let runs = match id == hub.device {
        true => System::here(),
        false => System::of(&hub.index, id),
    };
    device_icon(&hub.index, id, runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn every_agent_and_system_has_a_logo() {
        let agents = Harness::ALL.map(agent);
        let systems = System::ALL.map(System::icon);
        for name in agents.into_iter().chain(systems) {
            let path = format!("icons/{name}.svg");
            assert!(LOGOS.iter().any(|(logo, _)| *logo == path), "{name}");
        }
        assert!(Assets.load("icons/server.svg").unwrap().is_some());
    }
}
