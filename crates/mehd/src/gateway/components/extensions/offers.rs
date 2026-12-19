use super::State;
use meh_link::{
    api::extensions::{OfferedExtension, Yours},
    release::Version,
    shared,
};
use meh_proto::extension::{CODE, Package, asks_in, own_id};
use serde_json::Value;

macro_rules! offered {
    ($($folder:literal [$($file:literal),*]),* $(,)?) => {
        [$({
            let mut package = Package::new(from!($folder, "plugin.json"), "");
            $(package.files.insert($file.to_owned(), from!($folder, $file).into());)*
            package.code = package.files.remove(CODE).unwrap_or_default();
            package
        }),*]
    };
}

macro_rules! from {
    ($folder:literal, $file:literal) => {
        include_str!(concat!(
            "../../../../../meh-extensions/examples/",
            $folder,
            "/",
            $file
        ))
    };
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Offer {
    pub(super) id: String,
    pub(super) mark: String,
    pub(super) package: Package,
}

impl Offer {
    pub(super) fn of(package: Package) -> Result<Self, String> {
        Ok(Self {
            id: own_id(&package.name()?),
            mark: package.mark(),
            package,
        })
    }

    pub(super) fn shown(&self, yours: Yours) -> OfferedExtension {
        let manifest: Value = serde_json::from_str(&self.package.manifest).unwrap_or_default();
        let text = |it: &Value| it.as_str().map(str::to_owned);
        let its = &manifest["extensions"]["tools.meh"];
        let panel = [&its["panel"], &its["screens"]];
        let panel = panel.into_iter().find(|it| !it.is_null());
        let panel = panel.unwrap_or(&Value::Null);
        let program = self.package.program().ok().flatten();
        OfferedExtension {
            extension: self.id.clone(),
            name: text(&panel["name"]).unwrap_or_default(),
            icon: text(&panel["icon"]).unwrap_or_default(),
            about: text(&manifest["description"]).unwrap_or_default(),
            site: text(&manifest["homepage"]),
            api: its["api"]
                .as_u64()
                .and_then(|api| api.try_into().ok())
                .unwrap_or_default(),
            scopes: its["scopes"].clone(),
            runs: program.map(|program| program.words()),
            needs: text(&its["needs"]),
            tags: asks_in(&self.package.manifest).map_or(vec![], |asks| asks.tags),
            mark: self.mark.clone(),
            yours,
        }
    }
}

pub(super) fn all() -> Vec<Offer> {
    let all = offered![
        "browser" ["mcp.json", "server.mjs"],
        "ios-simulator" ["mcp.json", "server.mjs"],
    ];
    let all = all.into_iter();
    all.map(|package| Offer::of(package).expect("a test reads what's offered"))
        .collect()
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

fn is_within(offered: &Package, had: &Package) -> bool {
    let runs_nothing_else = match (offered.program(), had.program()) {
        (Ok(None), _) => true,
        (Ok(new), Ok(had)) => new == had,
        _ => false,
    };
    let (Ok(new), Ok(had)) = (asks_in(&offered.manifest), asks_in(&had.manifest)) else {
        return false;
    };
    let checks_nothing_new = new.tags.is_empty() || !had.tags.is_empty();
    runs_nothing_else && checks_nothing_new && new.scopes.is_within(&had.scopes)
}
