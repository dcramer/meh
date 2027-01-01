use crate::{app_state::AppState, ui};
use base64::{Engine as _, prelude::BASE64_STANDARD as STANDARD};
use gpui_kit::{AssetSource, Result, SharedString, assets::AllAssets};
use meh_client::{
    image_cache::Pictures,
    system::{System, device_icon, place_icon},
};
use meh_link::shared::Where;
use meh_proto::id::DeviceId;
use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::{Arc, PoisonError, RwLock},
};

macro_rules! logos {
    ($($name:literal $(from $extension:literal)?),* $(,)?) => {
        [$((concat!("icons/", $name, ".svg"), logos!(@$name $($extension)?))),*]
    };
    (@$name:literal) => {
        include_bytes!(concat!("../logos/", $name, ".svg"))
    };
    (@$name:literal $extension:literal) => {
        include_bytes!(concat!("../../../extensions/", $extension, "/icon.svg"))
    };
}

#[derive(rust_embed::RustEmbed)]
#[folder = "../../brand/icons/engraved"]
#[prefix = "icons/"]
struct Engraved;

const LOGOS: [(&str, &[u8]); 14] = logos![
    "agent-antigravity" from "antigravity",
    "agent-claude" from "claude",
    "agent-codex" from "codex",
    "dot",
    "github" from "github",
    "meh-face",
    "meh-face-asleep",
    "ring",
    "ring-later",
    "system-linux",
    "system-mac",
    "system-windows",
    "system-wsl",
    "updating",
];

const PUZZLE: &str = "icons/puzzle.svg";

static BROUGHT: RwLock<BTreeMap<String, Arc<[u8]>>> = RwLock::new(BTreeMap::new());

fn in_an_svg(png: &[u8], width: u32, height: u32) -> Vec<u8> {
    let png = STANDARD.encode(png);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}"><image width="{width}" height="{height}" href="data:image/png;base64,{png}"/></svg>"#
    );
    svg.into_bytes()
}

pub fn bring(drawings: &Pictures) {
    let drawings = drawings.iter();
    let drawings = drawings.map(|(name, png)| (name.clone(), in_an_svg(png, 24, 24).into()));
    let mut brought = BROUGHT.write().unwrap_or_else(PoisonError::into_inner);
    *brought = drawings.collect();
}

pub fn brought(name: &str) -> Option<Arc<[u8]>> {
    let brought = BROUGHT.read().unwrap_or_else(PoisonError::into_inner);
    brought.get(name).cloned()
}

fn in_the_app(path: &str) -> Option<Cow<'static, [u8]>> {
    match LOGOS.into_iter().find(|(name, _)| *name == path) {
        Some((_, logo)) => Some(Cow::Borrowed(logo)),
        None => Engraved::get(path)
            .map(|icon| icon.data)
            .or_else(|| AllAssets.load(path).ok().flatten()),
    }
}

pub fn is_in_the_app(name: &str) -> bool {
    in_the_app(&format!("icons/{name}.svg")).is_some()
}

fn greeting(name: &str) -> Option<&'static [u8]> {
    macro_rules! images {
        ($($scene:literal),*) => {
            match name {
                $(
                    concat!($scene, "-light") => Some(include_bytes!(concat!("../../../brand/greetings/", $scene, "-light.png"))),
                    concat!($scene, "-dark") => Some(include_bytes!(concat!("../../../brand/greetings/", $scene, "-dark.png"))),
                    concat!($scene, "-light-writing") => Some(include_bytes!(concat!("../../../brand/greetings/", $scene, "-light-writing.png"))),
                    concat!($scene, "-dark-writing") => Some(include_bytes!(concat!("../../../brand/greetings/", $scene, "-dark-writing.png"))),
                )*
                _ => None,
            }
        };
    }
    images!(
        "lamp-morning",
        "lamp-afternoon",
        "lamp-evening",
        "typewriter-morning",
        "typewriter-afternoon",
        "typewriter-evening",
        "spool-morning",
        "spool-afternoon",
        "spool-evening"
    )
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = path.strip_prefix("greetings/") {
            return Ok(greeting(name).map(|png| Cow::Owned(in_an_svg(png, 760, 310))));
        }
        let or_puzzle = || path.starts_with("icons/").then(|| in_the_app(PUZZLE))?;
        Ok(in_the_app(path).or_else(or_puzzle))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let logos = LOGOS.into_iter().filter(|(name, _)| name.starts_with(path));
        let mut all = AllAssets.list(path)?;
        all.extend(logos.map(|(name, _)| SharedString::from(name)));
        Ok(all)
    }
}

pub fn place(hub: &AppState, on: &Where) -> &'static str {
    match on {
        Where::Tag { tag } => ui::known_icon(&hub.index.tag(tag).icon),
        Where::Anywhere | Where::Computer { .. } => place_icon(on, |id| device(hub, id)),
    }
}

pub fn device(hub: &AppState, id: DeviceId) -> &'static str {
    let runs = match id == hub.device {
        true => System::here(),
        false => System::of(&hub.index, id),
    };
    device_icon(&hub.index, id, runs)
}

#[cfg(test)]
pub(crate) fn is_ours(name: &str) -> bool {
    let path = format!("icons/{name}.svg");
    LOGOS.into_iter().any(|(logo, _)| logo == path) || Engraved::get(&path).is_some()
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
            assert!(LOGOS.into_iter().any(|(logo, _)| logo == path), "{name}");
        }
        for (_, name) in meh_client::icons::SHARED
            .iter()
            .chain(meh_client::icons::DESKTOP_ONLY)
        {
            assert!(is_ours(name), "{name}");
        }
    }

    #[test]
    fn one_whose_drawing_hasnt_come_is_a_puzzle_piece() {
        let puzzle = Assets.load(PUZZLE).unwrap();
        assert!(puzzle.is_some() && !is_in_the_app("openrouter"));
        assert_eq!(Assets.load("icons/openrouter.svg").unwrap(), puzzle);
        assert_eq!(Assets.load("fonts/openrouter.ttf").unwrap(), None);
    }
}
