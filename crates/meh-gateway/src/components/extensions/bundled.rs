use super::catalog::Offer;
pub use crate::shared::sign_ins::App;
use crate::shared::sign_ins::{BuiltIn, WithASecret};
use meh_proto::{extension::InstalledExtension, profile::Harness};

pub(super) const IN_OLDER_ONES: [&str; 2] = ["changes", "files"];

const PUT_IN: [&str; 8] = [
    "pi",
    "grok",
    "copilot",
    "github",
    "sentry",
    "openrouter",
    "vercel",
    "opencode-go",
];

const SENTRYS: &str = "MEH_SENTRY_APP";
const GITHUBS: &str = "MEH_GITHUB_APP";
const GITHUBS_APPLICATIONS: &str = "https://api.github.com/applications";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Apps {
    pub sentry: String,
    pub github: Option<App>,
}

impl Apps {
    pub fn built_in() -> Self {
        Self {
            sentry: read(option_env!("MEH_SENTRY_APP").unwrap_or_default()),
            github: option_env!("MEH_GITHUB_APP").and_then(App::read),
        }
    }

    pub fn with_a_secret(&self) -> BuiltIn {
        let github = github(self);
        let id = github.id.parse().expect("a test reads what ships");
        let account = InstalledExtension::without_files(&github.package).account();
        let account = account.expect("a test reads what ships");
        let its = WithASecret {
            app: self.github.clone(),
            token: account.token().to_owned(),
            applications: GITHUBS_APPLICATIONS.to_owned(),
        };
        BuiltIn::new([(id, its)])
    }
}

fn read(text: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let is_one = text != "none" && text.chars().all(is_plain);
    if is_one {
        text.to_owned()
    } else {
        String::new()
    }
}

fn shipped(apps: &Apps, name: &str) -> Offer {
    let mut package = meh_bundle::package(name);
    let client = match name {
        "github" => {
            let app = apps.github.as_ref();
            Some((GITHUBS, app.map_or("", |app| &*app.id)))
        }
        "sentry" => Some((SENTRYS, &*apps.sentry)),
        _ => None,
    };
    if let Some((stands_for, client)) = client {
        package.manifest = package.manifest.replace(stands_for, &read(client)).into();
    }
    Offer::shipped(package).expect("a test reads what ships")
}

fn github(apps: &Apps) -> Offer {
    shipped(apps, "github")
}

pub(super) fn all(apps: &Apps) -> Vec<Offer> {
    put_in().map(|name| shipped(apps, name)).collect()
}

fn put_in() -> impl Iterator<Item = &'static str> {
    let agents = Harness::IN_MEH.into_iter().map(Harness::slug);
    agents.chain(IN_OLDER_ONES).chain(PUT_IN)
}

pub fn comes_with_meh(name: &str) -> bool {
    put_in().any(|its| its == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::extensions::Yours;
    use meh_proto::extension::{API, Account, ours_in};

    #[test]
    fn a_client_is_filled_in_and_a_build_without_one_still_has_it() {
        let apps = Apps {
            sentry: "c1".into(),
            github: App::read("c1 hush"),
        };
        let account = |offer: &Offer| {
            InstalledExtension::without_files(&offer.package)
                .account()
                .unwrap()
        };
        let with_one = |apps| {
            let all = all(apps).into_iter();
            all.filter(|it| {
                InstalledExtension::without_files(&it.package)
                    .account()
                    .is_some()
            })
        };
        let both = with_one(&apps).zip(with_one(&Apps::default()));
        let both = both.map(|(with, without)| {
            assert_eq!(with.id, without.id);
            assert_ne!(with.mark, without.mark);
            assert_eq!(account(&with).client(), "c1");
            assert!(!account(&without).can_sign_in());
            assert!(account(&without).is_that_of_another_build(&account(&with)));
            with.package.is_all_known().unwrap();
            assert!(with.package.fits());
            for never in [SENTRYS, GITHUBS, "hush"] {
                assert!(!with.package.manifest.contains(never));
            }
            let shown = with.shown(Yours::Current, API);
            [with.id, shown.name, shown.icon]
        });
        let both: Vec<_> = both.collect();
        let named = [
            ["github", "GitHub", "github"],
            ["sentry", "Sentry", "sentry"],
        ];
        assert_eq!(both, named);
    }

    #[test]
    fn every_agent_has_an_extension_that_is_named_and_drawn_like_it() {
        let all = all(&Apps::default()).into_iter();
        let agents = all.filter_map(|offer| {
            let kept = InstalledExtension::without_files(&offer.package);
            let agent = kept.agent(&offer.id)?;
            offer.package.is_all_known().unwrap();
            assert!(offer.package.fits());
            let shown = offer.shown(Yours::Current, API);
            assert!(shown.brings.agent && !shown.about.is_empty());
            Some((agent, [shown.extension, shown.name, shown.icon]))
        });
        let agents: Vec<_> = agents.collect();
        let named = |of: Harness| {
            let (id, name) = (of.slug().to_owned(), of.name().to_owned());
            (of, [id, name, format!("agent-{}", of.slug())])
        };
        let added = |id: &str, name: &str| {
            let of = Harness::added(id).unwrap();
            (of, [id.to_owned(), name.to_owned(), format!("agent-{id}")])
        };
        let expected: Vec<_> = Harness::IN_MEH
            .into_iter()
            .map(named)
            .chain([
                added("pi", "Pi"),
                added("grok", "Grok Build"),
                added("copilot", "GitHub Copilot"),
            ])
            .collect();
        assert_eq!(agents, expected);
    }

    #[test]
    fn a_provider_is_only_text_and_some_agent_can_use_it() {
        let kept = |offer: &Offer| InstalledExtension::without_files(&offer.package);
        let all = all(&Apps::default());
        let agents = all
            .iter()
            .filter_map(|offer| ours_in(&kept(offer).manifest).ok()?.agent);
        let agents: Vec<_> = agents.collect();
        let providers = all.iter().filter_map(|offer| {
            let provider = kept(offer).provider()?;
            offer.package.is_all_known().unwrap();
            let runs_nothing = offer.package.files.is_empty() && offer.package.code.is_empty();
            assert!(runs_nothing || kept(offer).is_an_agent());
            assert!(agents.iter().any(|agent| agent.speaks_with(&provider)));
            Some([offer.id.clone(), kept(offer).provider_name()?])
        });
        let named = [
            ["pi", "Radius"],
            ["openrouter", "OpenRouter"],
            ["vercel", "Vercel AI Gateway"],
            ["opencode-go", "OpenCode Go"],
        ];
        assert_eq!(providers.collect::<Vec<_>>(), named);
    }

    #[test]
    fn githubs_token_goes_to_its_three_hosts_and_says_who_you_are() {
        let github = github(&Apps::default());
        let it: Account = InstalledExtension::without_files(&github.package)
            .account()
            .unwrap();
        assert_eq!(it.signs_in_at(), "github.com");
        assert_eq!(it.word_for("github.com"), Some("Basic x-access-token"));
        let also: Vec<_> = it.also_used_at().collect();
        assert_eq!(also, ["api.github.com", "uploads.github.com"]);
        assert_eq!(it.scopes().collect::<Vec<_>>(), ["repo", "workflow"]);
        assert_eq!(it.who().unwrap().url(), "https://api.github.com/user");
    }

    #[test]
    fn a_build_has_a_client_or_says_that_it_has_none() {
        for (text, app) in [
            ("c1-a.b_c", "c1-a.b_c"),
            ("none", ""),
            ("", ""),
            ("a\"b", ""),
        ] {
            assert_eq!(read(text), app, "{text}");
        }
        assert_eq!(Apps::built_in(), Apps::default(), "tests have none");
    }
}
