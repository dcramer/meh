use super::{super::keeping::CHANGED, Kind, Listed, Offered, Shown, button, permissions::Wants};
use crate::gateway::{View, shared::access::Caller};
use meh_link::{
    api::{
        Scope,
        extensions::{
            AddExtension, ExtensionFrom, Yours,
            shown::{Adds, Another, Asked, Button, Does, Question},
        },
        threads::LetTrialRun,
        views::KeepTried,
    },
    build::hex,
    shared::State,
};
use meh_proto::{
    extension::{Kept, ours_in},
    id::ThreadId,
    words,
};
use serde_json::json;
use sha2::{Digest as _, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreed {
    Yes,
    ToAnother,
}

pub fn agreed_to(settings: &State, id: &str, mark: &str) -> String {
    let had = settings.extensions.get(id).map(|kept| {
        let is_on = settings.has_on(id);
        (&kept.mark, kept.on_since_ms, is_on)
    });
    let installation = settings.installation(id);
    let all = json!((id, had, installation, mark));
    hex(Sha256::new().chain_update(all.to_string()))
}

fn asked(settings: &State, (id, kept): (&str, &Kept), wants: &Wants, is_since: bool) -> Asked {
    let had = settings.extensions.get(id).filter(|_| is_since);
    let had = had.and_then(|had| Wants::of(id, had));
    Asked {
        name: Listed::of(id, kept).name,
        ..wants.asked(settings, had.as_ref())
    }
}

impl Offered {
    pub(super) fn wants(&self) -> Option<Wants> {
        let wants = Wants::of(&self.offer.id, &self.kept)?;
        let is_known = !self.kept.needs_a_newer_meh() && wants.says_what_an_agent_may(&self.kept);
        is_known.then_some(wants)
    }

    pub(super) fn wants_more(&self) -> bool {
        !matches!(self.yours, Yours::Older { wants_more: false })
    }

    pub(super) fn adds(&self, settings: &State) -> Adds {
        let (extension, mark) = (self.offer.id.clone(), self.offer.mark.clone());
        let agrees_to = Some(agreed_to(settings, &extension, &mark));
        let from = match self.yours {
            Yours::Older { .. } => ExtensionFrom::Update { extension, mark },
            _ => ExtensionFrom::Offer { extension, mark },
        };
        Adds {
            name: self.listed.name.clone(),
            adds: AddExtension { from, agrees_to },
        }
    }

    fn asked(&self, settings: &State, is_since: bool) -> Option<Asked> {
        let its = (self.offer.id.as_str(), &self.kept);
        Some(asked(settings, its, &self.wants()?, is_since))
    }
}

impl Shown {
    pub(super) fn adds(&self, it: &Offered) -> Option<Button> {
        let (settings, name) = (&self.index.state, &it.listed.name);
        let asks = Question {
            title: format!("Add {name}?"),
            text: format!("{}.", it.listed.about),
            is_experimental: it.listed.is_experimental,
            button: "Add".to_owned(),
            adds_an_agent: it.listed.kind == Kind::Agent,
            extensions: vec![it.asked(settings, false)?],
        };
        let each = vec![it.adds(settings)];
        Some(Button {
            asks: Some(asks),
            ..button("Add", format!("Add {name}"), Does::Adds { each })
        })
    }

    pub(super) fn updates_to(&self, all: &[&Offered]) -> Button {
        let settings = &self.index.state;
        let names: Vec<_> = all.iter().map(|it| it.listed.name.clone()).collect();
        let text = match all {
            [_] => "What it asks for has changed.",
            _ => "What they ask for has changed.",
        };
        let extensions = all.iter().filter_map(|it| it.asked(settings, true));
        let asks = all.iter().any(|it| it.wants_more()).then(|| Question {
            title: format!("Update {}?", words::all(&names)),
            text: text.to_owned(),
            button: "Update".to_owned(),
            extensions: extensions.collect(),
            ..Question::default()
        });
        let each = all.iter().map(|it| it.adds(settings)).collect();
        Button {
            asks,
            ..button("Update", "Update".to_owned(), Does::Adds { each })
        }
    }

    pub(in super::super) fn another(&self, id: &str) -> Option<Another> {
        let is_it = |it: &&Offered| it.offer.id == id;
        let now = match self.updates().find(is_it) {
            Some(update) => self.updates_to(&[update]),
            None => self.adds(self.to_add().find(is_it)?)?,
        };
        let why = CHANGED.to_owned();
        Some(Another { why, now })
    }
}

fn trust(so_only: &str) -> String {
    format!("Its program can do anything you can, so only {so_only} if you trust who made it.")
}

fn to_let_run() -> String {
    format!("Only in this thread. {}", trust("let it"))
}

fn to_agree_to(it: &Kept) -> String {
    let ours = ours_in(&it.manifest).ok();
    let only_a_page = ours.as_ref().filter(|ours| ours.panel.is_none());
    let everywhere = if only_a_page.is_some_and(|its| its.page_of_a_project().is_some()) {
        "You'll have it for every project. Search for it to open it."
    } else if only_a_page.is_some_and(|its| its.page_of_its_account().is_some()) {
        "Search for it to open it."
    } else {
        "You'll have it in every thread."
    };
    match it.program {
        Some(_) => format!("{everywhere} {}", trust("keep it")),
        None => everywhere.to_owned(),
    }
}

#[derive(Default)]
pub struct AsksOfATrial {
    pub lets_run: Option<Button>,
    pub keep: Option<Button>,
}

pub fn asks_of_a_trial(
    view: &View,
    caller: &Caller,
    thread: ThreadId,
    (id, kept): (&str, &Kept),
) -> AsksOfATrial {
    let settings = &view.index().state;
    let listed = Listed::of(id, kept);
    let (name, mark) = (&listed.name, kept.mark.clone());
    let asked = |is_since| {
        let asked = asked(settings, (id, kept), &Wants::of(id, kept)?, is_since);
        let runs = kept.program.as_ref().map(|its| its.command.clone());
        Some(vec![Asked { runs, ..asked }])
    };
    let lets_run = |extensions| Button {
        asks: Some(Question {
            title: format!("Let {name} run its program?"),
            text: to_let_run(),
            button: "Let it".to_owned(),
            extensions,
            ..Question::default()
        }),
        ..button(
            "Let it",
            "Let it".to_owned(),
            Does::LetsRun(LetTrialRun {
                thread,
                mark: mark.clone(),
            }),
        )
    };
    let (title, keeps) = match settings.extensions.contains_key(id) {
        true => (format!("Replace {name}?"), "Replace it"),
        false => (format!("Keep {name}?"), "Keep it"),
    };
    let agrees_to = Some(agreed_to(settings, id, &mark));
    let keep = |extensions| Button {
        asks: Some(Question {
            title,
            text: to_agree_to(kept),
            is_experimental: listed.is_experimental,
            button: keeps.to_owned(),
            extensions,
            ..Question::default()
        }),
        ..button(
            "Keep it",
            "Keep it".to_owned(),
            Does::Keeps(KeepTried {
                thread,
                mark: mark.clone(),
                agrees_to,
            }),
        )
    };
    let may_let_it = kept.runs_a_program() && view.may(caller, Scope::App);
    AsksOfATrial {
        lets_run: asked(false).filter(|_| may_let_it).map(lets_run),
        keep: asked(true)
            .filter(|_| view.may(caller, Scope::Admin))
            .map(keep),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::{API, Package};
    use serde_json::Value;

    fn toy(name: &str, api: u32) -> Package {
        let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
            "api": api, "panel": {"name": name, "icon": "box"},
        }}});
        Package::new(manifest.to_string(), "")
    }

    #[test]
    fn you_are_asked_to_trust_a_program() {
        let mut package = toy("Toy", API);
        let text = to_agree_to(&Kept::without_files(&package));
        assert!(!text.contains("trust"), "{text}");
        let servers = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
        let servers = servers.to_string().into();
        package.files.insert("mcp.json".to_owned(), servers);
        let text = to_agree_to(&Kept::without_files(&package));
        assert!(text.contains("only keep it if you trust"), "{text}");
        let text = to_let_run();
        assert!(text.contains("only let it if you trust"), "{text}");
    }

    #[test]
    fn one_with_only_a_page_says_where_it_will_be_and_is_listed_by_its_name() {
        let with = |ours: Value| {
            let extensions = json!({"tools.meh": ours});
            let manifest = json!({"name": "toy", "description": "A toy", "extensions": extensions});
            Kept::without_files(&Package::new(manifest.to_string(), ""))
        };
        let mut page = json!({"name": "States", "icon": "columns-3"});
        let its = with(json!({"api": API, "page": page}));
        let text = to_agree_to(&its);
        assert!(text.contains("for every project"), "{text}");
        assert_eq!(Listed::of("own:toy", &its).name, "States");
        page["of"] = json!("account");
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let of_account = with(json!({"api": API, "page": page, "account": account}));
        assert_eq!(to_agree_to(&of_account), "Search for it to open it.");
    }
}
