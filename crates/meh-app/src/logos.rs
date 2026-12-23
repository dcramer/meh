use crate::{hub::Hub, ui};
use base64::{Engine as _, prelude::BASE64_STANDARD as STANDARD};
use gpui_kit::{AssetSource, Result, SharedString, assets::AllAssets};
use meh_client::{
    drawings::Pictures,
    system::{System, device_icon, place_icon},
};
use meh_link::shared::Where;
use meh_proto::id::DeviceId;
use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::{Arc, LazyLock, PoisonError, RwLock},
};

macro_rules! logos {
    ($($name:literal),* $(,)?) => {
        [$((
            concat!("icons/", $name, ".svg"),
            include_bytes!(concat!("../logos/", $name, ".svg")),
        )),*]
    };
}

const LOGOS: [(&str, &[u8]); 9] = logos![
    "bent-line",
    "dot",
    "meh-face",
    "ring",
    "ring-later",
    "system-linux",
    "system-mac",
    "system-windows",
    "updating",
];

static UNTIL_THEY_COME: LazyLock<BTreeMap<String, &[u8]>> = LazyLock::new(|| {
    let all = meh_bundle::drawings().into_iter();
    all.map(|(name, svg)| (format!("icons/{name}.svg"), svg.as_bytes()))
        .collect()
});

static BROUGHT: RwLock<BTreeMap<String, Arc<[u8]>>> = RwLock::new(BTreeMap::new());

fn in_an_svg(png: &[u8]) -> Arc<[u8]> {
    let png = STANDARD.encode(png);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><image width="24" height="24" href="data:image/png;base64,{png}"/></svg>"#
    );
    svg.into_bytes().into()
}

pub fn bring(drawings: &Pictures) {
    let drawings = drawings.iter();
    let drawings = drawings.map(|(name, png)| (name.clone(), in_an_svg(png)));
    let mut brought = BROUGHT.write().unwrap_or_else(PoisonError::into_inner);
    *brought = drawings.collect();
}

pub fn brought(name: &str) -> Option<Arc<[u8]>> {
    let brought = BROUGHT.read().unwrap_or_else(PoisonError::into_inner);
    brought.get(name).cloned()
}

pub struct Assets;

fn here() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    let brought = UNTIL_THEY_COME.iter().map(|(name, svg)| (&**name, *svg));
    LOGOS.into_iter().chain(brought)
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match here().find(|(name, _)| *name == path) {
            Some((_, logo)) => Ok(Some(Cow::Borrowed(logo))),
            None => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let logos = here().filter(|(name, _)| name.starts_with(path));
        let mut all = AllAssets.list(path)?;
        all.extend(logos.map(|(name, _)| SharedString::from(name)));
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
            assert!(here().any(|(logo, _)| logo == path), "{name}");
        }
        assert!(Assets.load("icons/server.svg").unwrap().is_some());
    }
}
