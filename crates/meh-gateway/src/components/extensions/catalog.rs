use super::{Loaded, State, bundled::comes_with_meh, known_to, view_model::RequestedPermissions};
use meh_link::{
    api::extensions::{InPieces, OfferedExtension, Yours},
    release::Version,
    shared,
};
use meh_proto::extension::{
    GitSource, InstalledExtension, ONE_SHAPE, Origin, Package, as_written, is_experimental,
    ours_in, own_id,
};
use serde::Deserialize as _;
use serde_json::Value;
use std::collections::BTreeMap;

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
    pub(super) kept: InstalledExtension,
    pub(super) source: Option<GitSource>,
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
            kept: InstalledExtension::without_files(&package),
            package,
            source: None,
        }
    }

    pub(super) fn from_repository(
        name: &str,
        mark: &str,
        loaded: &Loaded,
        source: GitSource,
    ) -> Self {
        Self {
            id: own_id(name),
            mark: mark.to_owned(),
            package: loaded.package.clone(),
            kept: loaded.kept.clone(),
            source: Some(source),
        }
    }

    fn at_its_host(self, settings: &shared::State) -> Option<Self> {
        let kept = settings.extensions.get(&self.id);
        let kept = kept.filter(|_| settings.has_on(&self.id));
        match kept.and_then(|kept| kept.chosen_host.as_deref()) {
            Some(host) => self.hosted_at(host).ok(),
            None => Some(self),
        }
    }

    pub(super) fn hosted_at(&self, host: &str) -> Result<Self, String> {
        Ok(Self::named(self.id.clone(), self.package.hosted_at(host)?))
    }

    pub(super) fn repository(&self) -> Option<u64> {
        self.source.as_ref().map(|its| its.id)
    }

    pub(super) fn origin(&self) -> Origin {
        self.repository().map_or(Origin::Meh, Origin::Repository)
    }

    #[cfg(test)]
    pub(super) fn shown(&self, yours: Yours, knows: u32) -> OfferedExtension {
        self.shown_with(None, yours, knows)
    }

    pub(super) fn shown_with(
        &self,
        full: Option<&Package>,
        yours: Yours,
        knows: u32,
    ) -> OfferedExtension {
        let source = full.unwrap_or(&self.package);
        let older = known_to(knows, source);
        let package = older.as_ref().unwrap_or(source);
        let manifest: Value = serde_json::from_str(&package.manifest).unwrap_or_default();
        let text = |it: &Value| it.as_str().map(str::to_owned);
        let shown_as = ours_in(&package.manifest).map(|ours| ours.shown_as().clone());
        let shown_as = shown_as.unwrap_or_default();
        let program = package.program().ok().flatten();
        let ours = as_written(&package.manifest);
        let (ours, to_older) = match knows < ONE_SHAPE {
            true => (Value::Null, InPieces::deserialize(ours).unwrap_or_default()),
            false => (ours, InPieces::default()),
        };
        OfferedExtension {
            extension: self.id.clone(),
            name: shown_as.name,
            icon: shown_as.icon,
            about: text(&manifest["description"]).unwrap_or_default(),
            site: text(&manifest["homepage"]),
            brings: package.brings(),
            ours,
            to_older,
            runs: program.map(|program| program.words()),
            experimental: is_experimental(&package.manifest),
            mark: self.mark.clone(),
            yours,
        }
    }
}

pub(super) fn all() -> Vec<Offer> {
    let all = meh_bundle::names().filter(|name| !comes_with_meh(name));
    let all = all.map(|name| Offer::of(meh_bundle::package(name)));
    all.map(|offer| offer.expect("a test reads what's offered"))
        .collect()
}

pub(super) fn recommended() -> Vec<String> {
    RECOMMENDED.map(str::to_owned).to_vec()
}

pub(super) fn offered(state: &State, settings: &shared::State) -> impl Iterator<Item = Offer> {
    let all = state.offered.iter().cloned();
    all.filter_map(|offer| offer.at_its_host(settings))
}

pub(super) fn usual_hosts(state: &State) -> BTreeMap<String, String> {
    let hosts = state.offered.iter().filter_map(|offer| {
        let host = offer.package.self_hosted_at()?;
        Some((offer.id.clone(), host))
    });
    hosts.collect()
}

pub(super) fn yours(state: &State, settings: &shared::State, offer: &Offer, own: Version) -> Yours {
    let Some(kept) = settings.extensions.get(&offer.id) else {
        return Yours::Nothing;
    };
    if kept.origin() != Origin::Meh {
        return Yours::Own;
    }
    if kept.mark == offer.mark {
        return Yours::Current;
    }
    let from = kept.release.as_ref().and_then(|from| from.parse().ok());
    match from {
        None => Yours::Own,
        Some(from) if own <= from => Yours::Current,
        Some(_) => {
            let had = state.packages.get(&kept.mark);
            let is_within = |had: &Loaded| {
                RequestedPermissions::allows_update(&offer.id, &had.kept, &offer.kept)
            };
            let wants_nothing_more = had.is_some_and(is_within);
            Yours::Older {
                wants_more: !wants_nothing_more,
            }
        }
    }
}

pub(super) fn now(state: &State, settings: &shared::State, own: Version) -> Vec<(Offer, Yours)> {
    let is_removed = |id: &str| settings.extensions_off.contains(id);
    let offered = offered(state, settings).filter_map(|offer| {
        let kept = settings.extensions.get(&offer.id);
        let is_from_a_repository = kept.is_some_and(|kept| kept.source.is_some());
        let yours = match yours(state, settings, &offer, own) {
            _ if is_removed(&offer.id) && is_from_a_repository => Yours::Nothing,
            Yours::Own | Yours::Unknown if is_removed(&offer.id) => return None,
            _ if is_removed(&offer.id) => Yours::Nothing,
            yours => yours,
        };
        Some((offer, yours))
    });
    let mut all: Vec<_> = offered.collect();
    let kept = settings.extensions.iter().filter_map(|(id, kept)| {
        let loaded = state.packages.get(&kept.mark)?;
        Some(Offer {
            id: id.clone(),
            mark: kept.mark.clone(),
            package: loaded.package.clone(),
            kept: loaded.kept.clone(),
            source: kept.source.clone(),
        })
    });
    let removed = kept.filter(|offer| is_removed(&offer.id) && offer.source.is_none());
    for offer in removed {
        if !all.iter().any(|(its, _)| its.id == offer.id) {
            all.push((offer, Yours::Nothing));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_thats_recommended_is_offered() {
        let all: Vec<_> = all().into_iter().map(|offer| offer.id).collect();
        assert!(recommended().iter().all(|id| all.contains(id)));
    }
}
