use super::{
    super::{
        Loaded, catalog::Offer, full_package, installing::InstallExtension, repositories,
        storage::CHANGED,
    },
    ExtensionKind, ExtensionSummary, ExtensionViewModel, OfferEntry, button,
    permissions::RequestedPermissions,
};
use crate::{View, shared::access::Asker};
use meh_link::{
    api::{
        Scope,
        extensions::{
            AddExtension, AddFromRepository, ExtensionFrom, Yours,
            view_model::{Adds, Another, Button, ExtensionAction},
        },
        permissions::{Asked, Line, Question, Source},
        threads::LetTrialRun,
        views::KeepTried,
    },
    build::hex,
    shared::State,
    text_sanitize::{lines, on_one_line},
};
use meh_proto::{
    extension::{GitSource, InstalledExtension, Origin, Package, name_of, ours_in},
    formatting,
    id::ThreadId,
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeSet;

const PATH_ESCAPE_SET: AsciiSet = NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.');

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalOutcome {
    Accepted,
    Stale,
}

pub fn approval_digest(settings: &State, id: &str, mark: &str) -> String {
    let installed = settings.extensions.get(id).map(|kept| {
        let is_on = settings.has_on(id);
        (&kept.mark, kept.on_since_ms, is_on)
    });
    let installation = settings.installation(id);
    let namesakes = settings.extensions.iter().filter(|(other, _)| {
        *other != id && name_of(other) == name_of(id) && settings.has_on(other)
    });
    let namesakes: Vec<_> = namesakes.map(|(other, kept)| (other, &kept.mark)).collect();
    let payload = json!((id, installed, installation, mark, namesakes));
    hex(Sha256::new().chain_update(payload.to_string()))
}

fn replacement_warning(settings: &State, replaced: &[String]) -> String {
    let origins = replaced.iter().filter_map(|id| {
        let kept = settings.extensions.get(id)?;
        Some(match (kept.source.as_ref(), kept.origin()) {
            (Some(source), _) => source.repository.clone(),
            (None, Origin::Meh) => "meh".to_owned(),
            (None, _) => "your own files".to_owned(),
        })
    });
    let origins: BTreeSet<_> = origins.collect();
    let origins = formatting::all(&origins.into_iter().collect::<Vec<String>>());
    let lead = match replaced.len() {
        1 => format!("The one you have is from {origins}. It goes, with its sign-in"),
        _ => format!("Those you have are from {origins}. They go, with their sign-ins"),
    };
    format!("{lead}, notes and settings. This one starts fresh.")
}

fn build_asked(
    settings: &State,
    (id, kept): (&str, &InstalledExtension),
    permissions: &RequestedPermissions,
    diff_against_installed: bool,
) -> Asked {
    let previous = settings
        .extensions
        .get(id)
        .filter(|_| diff_against_installed);
    let previous = previous.and_then(|prev| RequestedPermissions::from_kept(id, prev));
    Asked {
        name: ExtensionSummary::from_kept(id, kept).name,
        ..permissions.to_asked(settings, previous.as_ref())
    }
}

impl OfferEntry {
    pub(super) fn requested_permissions(&self) -> Option<RequestedPermissions> {
        let permissions = RequestedPermissions::from_kept(&self.offer.id, &self.kept)?;
        let is_supported = !self.kept.needs_a_newer_meh() && permissions.covers_agent(&self.kept);
        is_supported.then_some(permissions)
    }

    pub(super) fn is_from_meh(&self) -> bool {
        self.offer.source.is_none()
    }

    fn install_action(&self, settings: &State) -> ExtensionAction {
        match self.offer.repository() {
            None => ExtensionAction::Adds {
                each: vec![self.add_payload(settings)],
            },
            Some(repository) => ExtensionAction::AddsFromRepository(AddFromRepository {
                repository,
                extension: self.offer.id.clone(),
                mark: self.offer.mark.clone(),
                agrees_to: approval_digest(settings, &self.offer.id, &self.offer.mark),
            }),
        }
    }

    pub(super) fn needs_approval(&self) -> bool {
        !matches!(self.yours, Yours::Older { wants_more: false })
    }

    pub(super) fn add_payload(&self, settings: &State) -> Adds {
        let (extension, mark) = (self.offer.id.clone(), self.offer.mark.clone());
        let agrees_to = Some(approval_digest(settings, &extension, &mark));
        let from = match self.yours {
            Yours::Older { .. } => ExtensionFrom::Update { extension, mark },
            _ => ExtensionFrom::Offer { extension, mark },
        };
        Adds {
            name: self.summary.name.clone(),
            adds: AddExtension { from, agrees_to },
        }
    }

    fn build_asked(&self, settings: &State, diff_against_installed: bool) -> Option<Asked> {
        let target = (self.offer.id.as_str(), &self.kept);
        let asked = build_asked(
            settings,
            target,
            &self.requested_permissions()?,
            diff_against_installed,
        );
        let program = self.kept.program.as_ref().filter(|_| !self.is_from_meh());
        Some(Asked {
            runs: program.map(|program| program.command.clone()),
            ..asked
        })
    }
}

impl ExtensionViewModel {
    pub(super) fn install_button(&self, entry: &OfferEntry) -> Option<Button> {
        let (settings, name) = (&self.index.state, &entry.summary.name);
        let replaced = settings.same_name_from_elsewhere(&entry.offer.id, entry.offer.origin());
        let (title, text, action_label) = match replaced.is_empty() {
            true => (
                format!("Add {name}?"),
                ensure_sentence(&entry.summary.about),
                "Add",
            ),
            false => (
                format!("Replace {name}?"),
                replacement_warning(settings, &replaced),
                "Replace",
            ),
        };
        let asks = Question {
            title,
            text,
            caution: None,
            is_experimental: entry.summary.is_experimental,
            button: action_label.to_owned(),
            adds_an_agent: entry.summary.kind == ExtensionKind::Agent,
            extensions: vec![entry.build_asked(settings, false)?],
            source: entry.offer.source.as_ref().map(git_source_info),
            asker: None,
            skills: vec![],
            automation: None,
        };
        let does = entry.install_action(settings);
        Some(Button {
            asks: Some(asks),
            ..button("Add", format!("Add {name}"), does)
        })
    }

    fn already_there(&self, entry: &OfferEntry) -> Option<Question> {
        let asks = self.install_button(entry)?.asks?;
        Some(Question {
            text: HAVE_IT_ELSEWHERE.to_owned(),
            ..asks
        })
    }

    pub(super) fn update_button(&self, entry: &OfferEntry) -> Button {
        if entry.is_from_meh() {
            return self.batch_update_button(&[entry]);
        }
        let settings = &self.index.state;
        let asks = entry.needs_approval().then(|| self.update_prompt(entry));
        let label = if asks.is_some() { "Review" } else { "Update" };
        Button {
            notice: asks.as_ref().map(|_| {
                super::status_text(
                    super::Tone::NeedsYou,
                    "There's a new version. The old one is still on",
                )
            }),
            asks,
            ..button(label, label.to_owned(), entry.install_action(settings))
        }
    }

    fn update_prompt(&self, entry: &OfferEntry) -> Question {
        let settings = &self.index.state;
        let installed = settings.extensions.get(&entry.offer.id);
        let text = if !entry.needs_approval() {
            "There's a new version. It asks for nothing new."
        } else if entry.kept.runs_a_program() {
            "It runs a program on your devices, so look at what changed first."
        } else if ours_in(&entry.kept.manifest).is_ok_and(|ours| ours.scopes.say) {
            "It can send messages, so look at what changed first."
        } else {
            "What it asks for has changed."
        };
        Question {
            title: format!("Update {}?", entry.summary.name),
            text: text.to_owned(),
            button: "Update".to_owned(),
            extensions: entry.build_asked(settings, true).into_iter().collect(),
            source: entry.offer.source.as_ref().map(|source| {
                match installed.and_then(|installed| installed.source.as_ref()) {
                    Some(previous) => source_diff_info(previous, source, entry.files_changed),
                    None => git_source_info(source),
                }
            }),
            ..Question::default()
        }
    }

    pub(super) fn batch_update_button(&self, entries: &[&OfferEntry]) -> Button {
        let settings = &self.index.state;
        let names: Vec<_> = entries
            .iter()
            .map(|entry| entry.summary.name.clone())
            .collect();
        let text = match entries {
            [_] => "What it asks for has changed.",
            _ => "What they ask for has changed.",
        };
        let extensions = entries
            .iter()
            .filter_map(|entry| entry.build_asked(settings, true));
        let asks = entries
            .iter()
            .any(|entry| entry.needs_approval())
            .then(|| Question {
                title: format!("Update {}?", formatting::all(&names)),
                text: text.to_owned(),
                button: "Update".to_owned(),
                extensions: extensions.collect(),
                ..Question::default()
            });
        let each = entries
            .iter()
            .map(|entry| entry.add_payload(settings))
            .collect();
        Button {
            asks,
            ..button(
                "Update",
                "Update".to_owned(),
                ExtensionAction::Adds { each },
            )
        }
    }

    pub(in super::super) fn refreshed_prompt(&self, id: &str, origin: Origin) -> Option<Another> {
        let matches_offer =
            |entry: &&OfferEntry| entry.offer.id == id && entry.offer.origin() == origin;
        let now = match self.available_updates().find(matches_offer) {
            Some(update) => {
                let button = self.update_button(update);
                let asks = button.asks.unwrap_or_else(|| self.update_prompt(update));
                Button {
                    asks: Some(asks),
                    ..button
                }
            }
            None => {
                let mut offered = self.offered.iter();
                let is_open = |yours| matches!(yours, Yours::Nothing | Yours::Own);
                self.install_button(
                    offered.find(|entry| matches_offer(entry) && is_open(entry.yours))?,
                )?
            }
        };
        let why = CHANGED.to_owned();
        Some(Another { why, now })
    }
}

impl OfferEntry {
    fn from_a_request(view: &View, wanted: &InstallExtension) -> crate::Result<Option<Self>> {
        let InstallExtension {
            extension,
            package: mark,
            source,
            ..
        } = wanted;
        let Some(package) = wanted.package_in_request(view)? else {
            return Ok(None);
        };
        let Ok(name) = package.name() else {
            return Ok(None);
        };
        let loaded = Loaded::of(package.clone());
        let offer = Offer::from_repository(&name, mark, &loaded, source.clone());
        if offer.id != *extension {
            return Ok(None);
        }
        let settings = &view.index().state;
        let yours = repositories::yours(settings, &offer);
        let had = settings.extensions.get(extension);
        let had = had.and_then(|had| full_package(view, &had.mark));
        let is_update = matches!(yours, Yours::Older { .. });
        Ok(Some(Self {
            files_changed: had
                .filter(|_| is_update)
                .and_then(|had| count_changed_files(&had, &package)),
            ..Self::new(offer, yours)
        }))
    }
}

pub fn install_prompt(
    view: &View,
    wanted: &InstallExtension,
) -> crate::Result<Option<(String, Question)>> {
    let InstallExtension {
        extension,
        package,
        source,
        ..
    } = wanted;
    let mut model = ExtensionViewModel::from_view(view, false, Some(extension));
    let matches_request = |entry: &OfferEntry| {
        let offer = &entry.offer;
        (&offer.id, &offer.mark, offer.repository()) == (extension, package, Some(source.id))
    };
    let mut entry = match OfferEntry::from_a_request(view, wanted)? {
        Some(entry) => entry,
        None => {
            let Some(at) = model.offered.iter().position(matches_request) else {
                return Ok(None);
            };
            model.offered.swap_remove(at)
        }
    };
    entry.offer.source = Some(source.clone());
    if entry.requested_permissions().is_none() {
        return Ok(None);
    }
    let question = match entry.yours {
        Yours::Older { .. } => model.update_prompt(&entry),
        Yours::Nothing | Yours::Own => {
            let Some(question) = model.install_button(&entry).and_then(|button| button.asks) else {
                return Ok(None);
            };
            question
        }
        Yours::Current => {
            let Some(question) = model.already_there(&entry) else {
                return Ok(None);
            };
            question
        }
        Yours::Unknown => return Ok(None),
    };
    Ok(Some((entry.summary.name, cleaned(question))))
}

pub fn offered_prompt(view: &View, extension: &str, mark: &str) -> Option<(String, Question)> {
    let model = ExtensionViewModel::from_view(view, false, Some(extension));
    let mut all = model.offered.iter();
    let entry = all.find(|entry| {
        entry.is_from_meh() && entry.offer.id == extension && entry.offer.mark == mark
    })?;
    entry.requested_permissions()?;
    let settings = &model.index.state;
    let question = match entry.yours {
        Yours::Older { .. } => model.update_prompt(entry),
        Yours::Nothing => model.install_button(entry)?.asks?,
        Yours::Own => {
            let replaced = settings.same_name_from_elsewhere(extension, Origin::Meh);
            model
                .install_button(entry)
                .filter(|_| !replaced.is_empty())?
                .asks?
        }
        Yours::Current => model.already_there(entry)?,
        Yours::Unknown => return None,
    };
    Some((entry.summary.name.clone(), cleaned(question)))
}

fn cleaned(question: Question) -> Question {
    let line = |line: Line| Line {
        words: on_one_line(&line.words),
        more: line.more.map(|more| on_one_line(&more)),
        ..line
    };
    let asked = |asked: Asked| Asked {
        name: on_one_line(&asked.name),
        brings: asked.brings.into_iter().map(line).collect(),
        may: asked.may.into_iter().map(line).collect(),
        runs: asked.runs.map(|runs| lines(&runs)),
    };
    let source = |source: Source| Source {
        repository: on_one_line(&source.repository),
        detail: on_one_line(&source.detail),
        words: on_one_line(&source.words),
        ..source
    };
    Question {
        title: on_one_line(&question.title),
        text: on_one_line(&question.text),
        extensions: question.extensions.into_iter().map(asked).collect(),
        source: question.source.map(source),
        ..question
    }
}

const HAVE_IT_ELSEWHERE: &str = "You have it already, but it isn't used in the project this was asked in. Adding it doesn't change that. You can, under Settings > Extensions.";
const GITHUB_URL: &str = "https://github.com";
const SHORT_COMMIT_LEN: usize = 7;

fn short_commit(commit: &str) -> &str {
    commit.get(..SHORT_COMMIT_LEN).unwrap_or(commit)
}

pub(super) fn repository_url(name: &str) -> String {
    format!("{GITHUB_URL}/{name}")
}

fn ensure_sentence(text: &str) -> String {
    match text.is_empty() || text.ends_with(['.', '!', '?', '…']) {
        true => text.to_owned(),
        false => format!("{text}."),
    }
}

pub(super) fn git_source_info(source: &GitSource) -> Source {
    let GitSource {
        repository,
        commit,
        folder,
        ..
    } = source;
    let folder = folder.split('/').map(|part| {
        let part = utf8_percent_encode(part, &PATH_ESCAPE_SET);
        part.to_string()
    });
    let folder = folder.collect::<Vec<_>>().join("/");
    let url = format!("{}/tree/{commit}/{folder}", repository_url(repository));
    Source {
        repository: repository.clone(),
        detail: format!("Commit {}", short_commit(commit)),
        words: format!("{repository} at {}", short_commit(commit)),
        url: url.trim_end_matches('/').to_owned(),
    }
}

pub(super) fn count_changed_files(old: &Package, new: &Package) -> Option<usize> {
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
    let old_migrations: std::collections::BTreeMap<_, _> = old
        .migrations
        .iter()
        .map(|migration| (&migration.name, &migration.sql))
        .collect();
    let new_migrations: std::collections::BTreeMap<_, _> = new
        .migrations
        .iter()
        .map(|migration| (&migration.name, &migration.sql))
        .collect();
    let migrations_changed = new_migrations
        .iter()
        .filter(|(name, sql)| old_migrations.get(*name) != Some(*sql))
        .count()
        + old_migrations
            .keys()
            .filter(|name| !new_migrations.contains_key(*name))
            .count();
    Some(
        changed.count()
            + removed.count()
            + pages
            + migrations_changed
            + usize::from(old.manifest != new.manifest)
            + usize::from(old.code != new.code),
    )
}

fn source_diff_info(previous: &GitSource, current: &GitSource, changed: Option<usize>) -> Source {
    let url = repository_url(&current.repository);
    let commit = short_commit(&current.commit);
    let detail = match changed {
        Some(n) => format!(
            "{} changed, now at commit {commit}",
            formatting::count(n as u64, "file")
        ),
        None => format!("Now at commit {commit}"),
    };
    Source {
        detail,
        url: format!("{url}/compare/{}...{}", previous.commit, current.commit),
        ..git_source_info(current)
    }
}

fn trust_warning(action: &str) -> String {
    format!("Its program can do anything you can, so only {action} if you trust who made it.")
}

fn trial_run_warning() -> String {
    format!("Only in this thread. {}", trust_warning("let it"))
}

fn keep_extension_description(kept: &InstalledExtension) -> String {
    let ours = ours_in(&kept.manifest).ok();
    let page_only = ours.as_ref().filter(|ours| ours.panel.is_none());
    let scope = if page_only.is_some_and(|ours| ours.has_any_project_page()) {
        "You'll have it for every project. Search for it to open it."
    } else if page_only.is_some_and(|ours| ours.has_any_account_page()) {
        "Search for it to open it."
    } else {
        "You'll have it in every thread."
    };
    match kept.program {
        Some(_) => format!("{scope} {}", trust_warning("keep it")),
        None => scope.to_owned(),
    }
}

#[derive(Default)]
pub struct TrialPrompts {
    pub run_button: Option<Button>,
    pub keep_button: Option<Button>,
}

pub fn trial_prompts(
    view: &View,
    asker: &Asker,
    thread: ThreadId,
    (id, kept): (&str, &InstalledExtension),
) -> TrialPrompts {
    let settings = &view.index().state;
    let summary = ExtensionSummary::from_kept(id, kept);
    let (name, mark) = (&summary.name, kept.mark.clone());
    let asked_list = |diff_against_installed| {
        let asked = build_asked(
            settings,
            (id, kept),
            &RequestedPermissions::from_kept(id, kept)?,
            diff_against_installed,
        );
        let runs = kept.program.as_ref().map(|program| program.command.clone());
        Some(vec![Asked { runs, ..asked }])
    };
    let build_run_button = |extensions| Button {
        asks: Some(Question {
            title: format!("Let {name} run its program?"),
            text: trial_run_warning(),
            button: "Let it".to_owned(),
            extensions,
            ..Question::default()
        }),
        ..button(
            "Let it",
            "Let it".to_owned(),
            ExtensionAction::LetsRun(LetTrialRun {
                thread,
                mark: mark.clone(),
            }),
        )
    };
    let replaced = settings.same_name_from_elsewhere(id, Origin::Own);
    let is_new = replaced.is_empty();
    let (title, keep_label) = match is_new && !settings.extensions.contains_key(id) {
        true => (format!("Keep {name}?"), "Keep it"),
        false => (format!("Replace {name}?"), "Replace it"),
    };
    let text = match is_new {
        true => keep_extension_description(kept),
        false => format!(
            "{} {}",
            replacement_warning(settings, &replaced),
            keep_extension_description(kept)
        ),
    };
    let agrees_to = Some(approval_digest(settings, id, &mark));
    let build_keep_button = |extensions| Button {
        asks: Some(Question {
            title,
            text,
            is_experimental: summary.is_experimental,
            button: keep_label.to_owned(),
            extensions,
            ..Question::default()
        }),
        ..button(
            "Keep it",
            "Keep it".to_owned(),
            ExtensionAction::Keeps(KeepTried {
                thread,
                mark: mark.clone(),
                agrees_to,
            }),
        )
    };
    let can_run_program = kept.runs_a_program() && asker.may(view, Scope::App);
    TrialPrompts {
        run_button: asked_list(false)
            .filter(|_| can_run_program)
            .map(build_run_button),
        keep_button: asked_list(is_new)
            .filter(|_| asker.may(view, Scope::Admin))
            .map(build_keep_button),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{MAX_DESCRIPTION_LEN, truncate_single_line},
        *,
    };
    use meh_proto::extension::{API, Package};
    use serde_json::Value;

    #[test]
    fn encodes_special_characters_in_folder_url() {
        let source = git_source_info(&GitSource {
            id: 7,
            repository: "acme/tools".to_owned(),
            commit: "0a1b2c3d".to_owned(),
            folder: "extensions/my c#".to_owned(),
        });
        let expected = "https://github.com/acme/tools/tree/0a1b2c3d/extensions/my%20c%23";
        assert_eq!(source.url, expected);
    }

    #[test]
    fn ensures_sentence_punctuation_and_truncates_single_line() {
        for (input, expected) in [("", ""), ("A toy", "A toy."), ("A toy.", "A toy.")] {
            assert_eq!(ensure_sentence(input), expected);
        }
        let long = "Looks\n\n fine ".repeat(100);
        let text = truncate_single_line(&long, MAX_DESCRIPTION_LEN);
        assert!(text.starts_with("Looks fine Looks") && text.chars().count() <= 201);
    }

    #[test]
    fn counts_changed_files_only_when_both_packages_are_loaded() {
        let mut old = Package::new("{}", "a");
        old.files.insert("a".into(), "1".into());
        old.files.insert("b".into(), "2".into());
        let mut new = old.clone();
        new.files.remove("b");
        new.files.insert("c".into(), "3".into());
        new.code = "b".into();
        assert_eq!(count_changed_files(&old, &new), Some(3));
        assert_eq!(count_changed_files(&old, &new.to_be_fetched()), None);
    }

    fn toy(name: &str, api: u32) -> Package {
        let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
            "api": api, "panel": {"name": name, "icon": "box"},
        }}});
        Package::new(manifest.to_string(), "")
    }

    #[test]
    fn program_extensions_include_trust_warning() {
        let mut package = toy("Toy", API);
        let text = keep_extension_description(&InstalledExtension::without_files(&package));
        assert!(!text.contains("trust"), "{text}");
        let servers = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
        let servers = servers.to_string().into();
        package.files.insert("mcp.json".to_owned(), servers);
        let text = keep_extension_description(&InstalledExtension::without_files(&package));
        assert!(text.contains("only keep it if you trust"), "{text}");
        let text = trial_run_warning();
        assert!(text.contains("only let it if you trust"), "{text}");
    }

    #[test]
    fn page_only_extension_describes_scope_and_uses_page_name() {
        let with = |ours: Value| {
            let extensions = json!({"tools.meh": ours});
            let manifest = json!({"name": "toy", "description": "A toy", "extensions": extensions});
            InstalledExtension::without_files(&Package::new(manifest.to_string(), ""))
        };
        let mut page = json!({"name": "States", "icon": "columns-3"});
        let project_page = with(json!({"api": API, "page": page}));
        let text = keep_extension_description(&project_page);
        assert!(text.contains("for every project"), "{text}");
        assert_eq!(
            ExtensionSummary::from_kept("own:toy", &project_page).name,
            "States"
        );
        page["of"] = json!("account");
        let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
            "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let account_page = with(json!({"api": API, "page": page, "account": account}));
        assert_eq!(
            keep_extension_description(&account_page),
            "Search for it to open it."
        );
    }
}
