use super::{super::keeping::CHANGED, Kind, Listed, Offered, Shown, button, permissions::Wants};
use crate::gateway::{View, shared::access::Caller};
use meh_link::{
    api::{
        Scope,
        extensions::{
            AddExtension, AddFromRepository, ExtensionFrom, Yours,
            shown::{Adds, Another, Asked, Button, Does, Question, Source},
        },
        threads::LetTrialRun,
        views::KeepTried,
    },
    build::hex,
    shared::State,
};
use meh_proto::{
    extension::{GitSource, Kept, Origin, Package, name_of, ours_in},
    id::ThreadId,
    words,
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use sha2::{Digest as _, Sha256};

const NOT_IN_A_PATH: AsciiSet = NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.');
const WHAT_REPLACING_DOES: &str =
    "The one you have goes, with its sign-in, notes and settings. This one starts fresh.";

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
    let namesakes = settings
        .extensions
        .iter()
        .filter(|(its, _)| *its != id && name_of(its) == name_of(id) && settings.has_on(its));
    let namesakes: Vec<_> = namesakes.map(|(its, kept)| (its, &kept.mark)).collect();
    let all = json!((id, had, installation, mark, namesakes));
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

    pub(super) fn is_from_meh(&self) -> bool {
        self.offer.source.is_none()
    }

    fn adds_it(&self, settings: &State) -> Does {
        match self.offer.repository() {
            None => Does::Adds {
                each: vec![self.adds(settings)],
            },
            Some(repository) => Does::AddsFromRepository(AddFromRepository {
                repository,
                extension: self.offer.id.clone(),
                mark: self.offer.mark.clone(),
                agrees_to: agreed_to(settings, &self.offer.id, &self.offer.mark),
            }),
        }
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
        let asked = asked(settings, its, &self.wants()?, is_since);
        let program = self.kept.program.as_ref().filter(|_| !self.is_from_meh());
        Some(Asked {
            runs: program.map(|its| its.command.clone()),
            ..asked
        })
    }
}

impl Shown {
    pub(super) fn adds(&self, it: &Offered) -> Option<Button> {
        let (settings, name) = (&self.index.state, &it.listed.name);
        let replaces = settings.same_name_from_elsewhere(&it.offer.id, it.offer.origin());
        let (title, text, answer) = match replaces.is_empty() {
            true => (
                format!("Add {name}?"),
                as_a_sentence(&it.listed.about),
                "Add",
            ),
            false => (
                format!("Replace {name}?"),
                WHAT_REPLACING_DOES.to_owned(),
                "Replace",
            ),
        };
        let asks = Question {
            title,
            text,
            is_experimental: it.listed.is_experimental,
            button: answer.to_owned(),
            adds_an_agent: it.listed.kind == Kind::Agent,
            extensions: vec![it.asked(settings, false)?],
            source: it.offer.source.as_ref().map(source_of),
        };
        let does = it.adds_it(settings);
        Some(Button {
            asks: Some(asks),
            ..button("Add", format!("Add {name}"), does)
        })
    }

    pub(super) fn update_to(&self, it: &Offered) -> Button {
        let Some(source) = it.offer.source.as_ref() else {
            return self.updates_to(&[it]);
        };
        let settings = &self.index.state;
        let had = settings.extensions.get(&it.offer.id);
        let text = if it.kept.runs_a_program() {
            "It runs a program on your devices, so look at what changed first."
        } else if ours_in(&it.kept.manifest).is_ok_and(|ours| ours.scopes.say) {
            "It can send messages, so look at what changed first."
        } else {
            "What it asks for has changed."
        };
        let asks = it.wants_more().then(|| Question {
            title: format!("Update {}?", it.listed.name),
            text: text.to_owned(),
            button: "Update".to_owned(),
            extensions: it.asked(settings, true).into_iter().collect(),
            source: Some(match had.and_then(|had| had.source.as_ref()) {
                Some(had) => changes_between(had, source, it.files_changed),
                None => source_of(source),
            }),
            ..Question::default()
        });
        let label = if asks.is_some() { "Review" } else { "Update" };
        Button {
            notice: asks.as_ref().map(|_| {
                super::says(
                    super::Tone::NeedsYou,
                    "There's a new version. The old one is still on",
                )
            }),
            asks,
            ..button(label, label.to_owned(), it.adds_it(settings))
        }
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

    pub(in super::super) fn another(&self, id: &str, origin: Origin) -> Option<Another> {
        let is_it = |it: &&Offered| it.offer.id == id && it.offer.origin() == origin;
        let now = match self.updates().find(is_it) {
            Some(update) => self.update_to(update),
            None => {
                let mut offered = self.offered.iter();
                let is_open = |yours| matches!(yours, Yours::Nothing | Yours::Own);
                self.adds(offered.find(|it| is_it(it) && is_open(it.yours))?)?
            }
        };
        let why = CHANGED.to_owned();
        Some(Another { why, now })
    }
}

const GITHUB: &str = "https://github.com";
const SHORT: usize = 7;

fn in_short(commit: &str) -> &str {
    commit.get(..SHORT).unwrap_or(commit)
}

pub(super) fn repository_url(name: &str) -> String {
    format!("{GITHUB}/{name}")
}

fn as_a_sentence(words: &str) -> String {
    match words.is_empty() || words.ends_with(['.', '!', '?', '…']) {
        true => words.to_owned(),
        false => format!("{words}."),
    }
}

pub(super) fn source_of(source: &GitSource) -> Source {
    let GitSource {
        repository,
        commit,
        folder,
        ..
    } = source;
    let folder = folder.split('/').map(|part| {
        let part = utf8_percent_encode(part, &NOT_IN_A_PATH);
        part.to_string()
    });
    let folder = folder.collect::<Vec<_>>().join("/");
    let url = format!("{}/tree/{commit}/{folder}", repository_url(repository));
    Source {
        repository: repository.clone(),
        detail: format!("Commit {}", in_short(commit)),
        words: format!("{repository} at {}", in_short(commit)),
        url: url.trim_end_matches('/').to_owned(),
    }
}

pub(super) fn files_changed(old: &Package, new: &Package) -> Option<usize> {
    if old.to_fetch.is_some() || new.to_fetch.is_some() {
        return None;
    }
    let changed = new
        .files
        .iter()
        .filter(|(path, text)| old.files.get(*path) != Some(*text));
    let removed = old
        .files
        .keys()
        .filter(|path| !new.files.contains_key(*path));
    let pages = match (&old.view, &new.view) {
        (Some(old), Some(new)) => {
            usize::from(old.html != new.html) + usize::from(old.code != new.code)
        }
        (None, None) => 0,
        _ => 2,
    };
    Some(
        changed.count()
            + removed.count()
            + pages
            + usize::from(old.manifest != new.manifest)
            + usize::from(old.code != new.code),
    )
}

fn changes_between(had: &GitSource, now: &GitSource, changed: Option<usize>) -> Source {
    let url = repository_url(&now.repository);
    let commit = in_short(&now.commit);
    let detail = match changed {
        Some(n) => format!(
            "{} changed, now at commit {commit}",
            words::count(n as u64, "file")
        ),
        None => format!("Now at commit {commit}"),
    };
    Source {
        detail,
        url: format!("{url}/compare/{}...{}", had.commit, now.commit),
        ..source_of(now)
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
    let from_elsewhere = settings.same_name_from_elsewhere(id, Origin::Own);
    let is_new = from_elsewhere.is_empty();
    let (title, keeps) = match is_new && !settings.extensions.contains_key(id) {
        true => (format!("Keep {name}?"), "Keep it"),
        false => (format!("Replace {name}?"), "Replace it"),
    };
    let text = match is_new {
        true => to_agree_to(kept),
        false => format!("{WHAT_REPLACING_DOES} {}", to_agree_to(kept)),
    };
    let agrees_to = Some(agreed_to(settings, id, &mark));
    let keep = |extensions| Button {
        asks: Some(Question {
            title,
            text,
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
        keep: asked(is_new)
            .filter(|_| view.may(caller, Scope::Admin))
            .map(keep),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{LONGEST_ABOUT, in_one_line},
        *,
    };
    use meh_proto::extension::{API, Package};
    use serde_json::Value;

    #[test]
    fn a_folder_with_any_name_has_a_link() {
        let source = source_of(&GitSource {
            id: 7,
            repository: "acme/tools".to_owned(),
            commit: "0a1b2c3d".to_owned(),
            folder: "extensions/my c#".to_owned(),
        });
        let its = "https://github.com/acme/tools/tree/0a1b2c3d/extensions/my%20c%23";
        assert_eq!(source.url, its);
    }

    #[test]
    fn what_an_author_wrote_is_one_short_sentence() {
        for (wrote, says) in [("", ""), ("A toy", "A toy."), ("A toy.", "A toy.")] {
            assert_eq!(as_a_sentence(wrote), says);
        }
        let long = "Looks\n\n fine ".repeat(100);
        let words = in_one_line(&long, LONGEST_ABOUT);
        assert!(words.starts_with("Looks fine Looks") && words.chars().count() <= 201);
    }

    #[test]
    fn counts_changed_files_only_when_both_packages_are_here() {
        let mut old = Package::new("{}", "a");
        old.files.insert("a".into(), "1".into());
        old.files.insert("b".into(), "2".into());
        let mut new = old.clone();
        new.files.remove("b");
        new.files.insert("c".into(), "3".into());
        new.code = "b".into();
        assert_eq!(files_changed(&old, &new), Some(3));
        assert_eq!(files_changed(&old, &new.to_be_fetched()), None);
    }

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
