use crate::{hub::Hub, ui};
use gpui_kit::{AssetSource, Result, SharedString, assets::AllAssets};
use meh_client::system::{System, device_icon, place_icon};
use meh_link::shared::Where;
use meh_proto::id::DeviceId;
use std::borrow::Cow;

macro_rules! logos {
    ($($name:literal),* $(,)?) => {
        [$((
            concat!("icons/", $name, ".svg"),
            include_bytes!(concat!("../logos/", $name, ".svg")),
        )),*]
    };
}

const LOGOS: [(&str, &[u8]); 15] = logos![
    "agent-antigravity",
    "agent-claude",
    "agent-codex",
    "agent-pi",
    "bent-line",
    "dot",
    "meh-face",
    "openrouter",
    "ring",
    "ring-later",
    "sentry",
    "system-linux",
    "system-mac",
    "system-windows",
    "updating",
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

pub fn place(hub: &Hub, on: &Where) -> &'static str {
    match on {
        Where::Tag { tag } => ui::known_icon(&hub.index.tag(tag).icon),
        Where::Anywhere | Where::Computer { .. } => place_icon(on, |id| device(hub, id)),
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
    use meh_client::harness::agent_icon;
    use meh_proto::profile::Harness;
    use std::prelude::v1::test;

    #[test]
    fn every_agent_and_system_has_a_logo() {
        let agents = Harness::IN_MEH.map(agent_icon);
        let systems = System::ALL.map(|system| system.icon().to_owned());
        for name in agents.into_iter().chain(systems) {
            let path = format!("icons/{name}.svg");
            assert!(LOGOS.iter().any(|(logo, _)| *logo == path), "{name}");
        }
        assert!(Assets.load("icons/server.svg").unwrap().is_some());
    }
}
