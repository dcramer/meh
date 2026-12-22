use super::State;
use meh_link::{
    api::extensions::{OfferedExtension, Yours},
    release::Version,
    shared,
};
use meh_proto::extension::{CODE, Package, is_experimental, ours_in, own_id};
use serde_json::Value;

const RECOMMENDED: [&str; 4] = [
    "own:browser",
    "own:ios-simulator",
    "own:android-emulator",
    "own:blender",
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Offer {
    pub(super) id: String,
    pub(super) mark: String,
    pub(super) package: Package,
}

impl Offer {
    pub(super) fn of(package: Package) -> Result<Self, String> {
        Ok(Self::named(own_id(&package.name()?), package))
    }

    pub(super) fn shipped(package: Package) -> Result<Self, String> {
        Ok(Self::named(package.name()?, package))
    }

    fn named(id: String, package: Package) -> Self {
        Self {
            id,
            mark: package.mark(),
            package,
        }
    }

    pub(super) fn shown(&self, yours: Yours) -> OfferedExtension {
        let manifest: Value = serde_json::from_str(&self.package.manifest).unwrap_or_default();
        let text = |it: &Value| it.as_str().map(str::to_owned);
        let its = &manifest["extensions"]["tools.meh"];
        let ours = ours_in(&self.package.manifest).ok();
        let shown_as = ours.map(|ours| ours.shown_as().clone()).unwrap_or_default();
        let program = self.package.program().ok().flatten();
        OfferedExtension {
            extension: self.id.clone(),
            name: shown_as.name,
            icon: shown_as.icon,
            about: text(&manifest["description"]).unwrap_or_default(),
            site: text(&manifest["homepage"]),
            brings: self.package.brings(),
            api: its["api"]
                .as_u64()
                .and_then(|api| api.try_into().ok())
                .unwrap_or_default(),
            scopes: its["scopes"].clone(),
            account: its["account"].clone(),
            commands: its["commands"].clone(),
            agent: its["agent"].clone(),
            provider: its["provider"].clone(),
            sends_threads: its["sends_threads"] == true,
            settings_writes: its["settings_writes"] == true,
            runs: program.map(|program| program.words()),
            on_device: self.package.runs_on_the_device(),
            needs: text(&its["needs"]),
            experimental: is_experimental(&self.package.manifest),
            mark: self.mark.clone(),
            yours,
        }
    }
}

pub(super) fn all() -> Vec<Offer> {
    let all = packages![
        "android-emulator" ["mcp.json", "server.mjs"],
        "blender" ["mcp.json", "server.mjs", "view.py"],
        "browser" ["mcp.json", "server.mjs"],
        "graph" ["tools.meh/main.ts"],
        "ios-simulator" ["mcp.json", "server.mjs"],
    ];
    let all = all.into_iter();
    all.map(|package| Offer::of(package).expect("a test reads what's offered"))
        .collect()
}

pub(super) fn recommended(offered: &[Offer]) -> Vec<String> {
    let is_offered = |id: &&str| offered.iter().any(|offer| offer.id == *id);
    let all = RECOMMENDED.into_iter().filter(is_offered);
    all.map(str::to_owned).collect()
}

pub(super) fn yours(state: &State, settings: &shared::State, offer: &Offer, own: Version) -> Yours {
    let Some(kept) = settings.extensions.get(&offer.id) else {
        return Yours::Nothing;
    };
    if kept.mark == offer.mark {
        return Yours::Current;
    }
    let from = kept.release.as_ref().and_then(|from| from.parse().ok());
    match from {
        None => Yours::Own,
        Some(from) if own <= from => Yours::Current,
        Some(_) => {
            let had = state.packages.get(&kept.mark);
            let wants_nothing_more = had.is_some_and(|had| is_within(&offer.package, had));
            Yours::Older {
                wants_more: !wants_nothing_more,
            }
        }
    }
}

pub(super) fn now(state: &State, settings: &shared::State, own: Version) -> Vec<(Offer, Yours)> {
    let is_removed = |id: &str| settings.extensions_off.contains(id);
    let offered = state.offered.iter().filter_map(|offer| {
        let yours = match yours(state, settings, offer, own) {
            Yours::Own | Yours::Unknown if is_removed(&offer.id) => return None,
            _ if is_removed(&offer.id) => Yours::Nothing,
            yours => yours,
        };
        Some((offer.clone(), yours))
    });
    let mut all: Vec<_> = offered.collect();
    let kept = settings.extensions.iter().filter_map(|(id, kept)| {
        Some(Offer {
            id: id.clone(),
            mark: kept.mark.clone(),
            package: state.packages.get(&kept.mark)?.clone(),
        })
    });
    let removed = kept.chain(state.in_the_app.iter().cloned());
    let removed = removed.filter(|offer| is_removed(&offer.id));
    for offer in removed {
        if !all.iter().any(|(its, _)| its.id == offer.id) {
            all.push((offer, Yours::Nothing));
        }
    }
    all
}

pub(super) fn is_within(offered: &Package, had: &Package) -> bool {
    let has_no_other_server = match (offered.server(), had.server()) {
        (Ok(None), _) => true,
        (Ok(new), Ok(had)) => new == had,
        _ => false,
    };
    let (Ok(new), Ok(had)) = (ours_in(&offered.manifest), ours_in(&had.manifest)) else {
        return false;
    };
    let is_had = |(name, command)| had.commands.get(name) == Some(command);
    let has_no_other_command = new.commands.iter().all(is_had);
    let signs_in_nowhere_else = match (new.account, had.account) {
        (None, _) => true,
        (Some(new), Some(had)) => new.is_within(&had),
        (Some(_), None) => false,
    };
    has_no_other_server
        && has_no_other_command
        && signs_in_nowhere_else
        && (!new.sends_threads || had.sends_threads)
        && (!new.settings_writes || had.settings_writes)
        && new.scopes.is_within(&had.scopes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_thats_recommended_is_offered() {
        assert_eq!(recommended(&all()), RECOMMENDED);
        assert!(recommended(&[]).is_empty());
    }
}
