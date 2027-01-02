use crate::{
    profiles,
    services::{self, Doing, Services},
    skills,
};
use meh_client::{
    connectors::{self, Act, Row as ConnectorRow},
    extensions::Pages,
    filter_threshold::is_many,
    formatting::sentence,
    overview::icon_or_puzzle,
    project_page::Icon as PageIcon,
    provider_keys, skills as client_skills,
};
use meh_link::{
    api::{
        Index, Scope,
        extensions::SetupIs,
        skill_sources::{SetSkills, SkillIsNow},
        views::Inside,
    },
    keys::replace_private,
    shared::{ExtensionSummary, SkillOrigin, ToolOwner},
};
use meh_phone_api::DeviceInfo;
use meh_proto::{extension::ExtensionId, thread::State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
};

const IN_BROWSER: &str = "Finish in your browser";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct KeptPrefs {
    finishes_quietly: bool,
}

#[derive(Default)]
pub struct Prefs {
    file: Option<PathBuf>,
    kept: KeptPrefs,
}

pub fn prefs_file(home: &Path) -> PathBuf {
    home.join("prefs.json")
}

impl Prefs {
    pub fn load(file: PathBuf) -> Self {
        let kept = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            file: Some(file),
            kept,
        }
    }

    pub fn memory() -> Self {
        Self {
            file: None,
            kept: KeptPrefs::default(),
        }
    }

    pub fn finishes_quietly(&self) -> bool {
        self.kept.finishes_quietly
    }

    pub fn set_finishes_quietly(&mut self, quietly: bool) -> io::Result<()> {
        if self.kept.finishes_quietly == quietly {
            return Ok(());
        }
        let next = KeptPrefs {
            finishes_quietly: quietly,
        };
        if let Some(file) = &self.file {
            replace_private(file, &serde_json::to_vec(&next)?)?;
        }
        self.kept = next;
        Ok(())
    }
}

pub fn set_skill_request(
    index: &Index,
    source: &SkillOrigin,
    skill_id: &str,
    on: bool,
    expected_sum: Option<&str>,
) -> Result<SetSkills, String> {
    let Some(found) = client_skills::source(index, source) else {
        return Err("This skill is no longer available.".into());
    };
    let Some(skill) = found.is.skill(skill_id) else {
        return Err("This skill is no longer available.".into());
    };
    if skill.review.is_some() {
        return Err("That skill needs a review first.".into());
    }
    if skill.is == SkillIsNow::CantBeUsed {
        return Err("That skill can't be changed right now.".into());
    }
    let (mut yes, mut off) = (BTreeMap::new(), BTreeSet::new());
    if on {
        let Some(current_sum) = skill.sum.as_deref() else {
            return Err("That skill can't be changed right now.".into());
        };
        if expected_sum != Some(current_sum) {
            return Err("That skill changed. Review it before turning it on.".into());
        }
        yes.insert(skill_id.to_owned(), current_sum.to_owned());
    } else {
        off.insert(skill_id.to_owned());
    }
    Ok(SetSkills {
        from: found.is.from,
        yes,
        off,
    })
}

fn account_view(row: &ConnectorRow, its: &Services) -> Value {
    let acts = its.offers(row);
    let in_browser = its.in_browser == Some(row.id);
    let is_switching = row.way_in.acts.contains(&Act::SwitchAccount);
    let (words, about) = match (in_browser, is_switching) {
        (true, true) => (row.way_in.words.as_str(), IN_BROWSER),
        (true, false) => (IN_BROWSER, ""),
        (false, _) => (row.way_in.words.as_str(), row.way_in.about.as_str()),
    };
    let wants_key = row.way_in.needs_you
        && (row.way_in.acts.iter()).any(|act| matches!(act, Act::SetKey(_) | Act::ChangeKey(_)));
    let desktop_note = if wants_key && !its.may(Scope::Admin) {
        Some("Set the key in the desktop app.")
    } else if services::signs_in(row) && !its.may(Scope::Manage) {
        Some("Sign in from the desktop app.")
    } else {
        None
    };
    json!({
        "owner": row.id,
        "words": words,
        "about": about,
        "needs_you": row.way_in.needs_you,
        "main": acts.main,
        "more": acts.more,
        "doing": (its.doing)(row.id).filter(|doing| *doing == Doing::SigningOut).map(Doing::words),
        "is_checking": its.is_checking(row),
        "desktop_note": desktop_note,
        "in_browser": in_browser,
    })
}

fn linked_skills(index: &Index, whose: ToolOwner, manages: bool, stale: bool) -> Option<Value> {
    let source = client_skills::source(index, &SkillOrigin::Connector(whose))?;
    Some(json!({
        "id": source.is.from.to_string(),
        "how_many": source.how_many(),
        "needs_you": source.is.review.is_some() && manages && !stale,
    }))
}

pub fn connectors(index: &Index, its: &Services) -> Vec<Value> {
    let (manages, stale) = (its.may(Scope::Manage), its.stale);
    let rows = connectors::rows(index);
    rows.into_iter()
        .map(|row| {
            let id = match row.id {
                ToolOwner::Connector(id) => id.to_string(),
                ToolOwner::Extension(id) => id.to_string(),
            };
            let problems = its.problems(&row);
            let needs_you = row.waits_for_a_sign_in() && !stale;
            let action_needs_you = needs_you && manages && services::signs_in(&row);
            let mark = if needs_you {
                Some("needs_you")
            } else if !problems.is_empty() && !stale {
                Some("failed")
            } else {
                None
            };
            let subtitle = if row.waits_for_a_sign_in() {
                let status = row.wants_sign_in.unwrap_or(&row.way_in.words);
                match &row.host {
                    Some(host) => format!("{status} · {host}"),
                    None => status.to_owned(),
                }
            } else if let Some(problem) = problems.first() {
                problem.clone()
            } else if let Some(host) = &row.host {
                host.clone()
            } else if row.is_on_the_device {
                "On your computers".to_owned()
            } else {
                row.address.clone()
            };
            let used_in = index
                .state
                .used_in(row.id)
                .map(|scope| scope.words(&index.state));
            let aloud = [
                Some(row.name.as_str()),
                row.only_for.as_deref(),
                Some(subtitle.as_str()),
            ]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
            let account = account_view(&row, its);
            let skills = linked_skills(index, row.id, manages, stale);
            json!({
                "id": id,
                "owner": row.id,
                "name": row.name,
                "icon": meh_client::icons::CONNECTOR,
                "host": row.host,
                "address": row.address,
                "is_on_the_device": row.is_on_the_device,
                "subtitle": subtitle,
                "only_for": row.only_for,
                "used_in": used_in,
                "mark": mark,
                "needs_you": action_needs_you,
                "account": account,
                "problems": problems,
                "skills": skills,
                "aloud": aloud,
            })
        })
        .collect()
}

fn source_icon(icon: &PageIcon) -> String {
    match icon {
        PageIcon::Of(name) => (*name).to_owned(),
        PageIcon::Extension(name) => icon_or_puzzle(name).to_owned(),
        PageIcon::Site(_) => meh_client::icons::CONNECTOR.to_owned(),
    }
}

pub fn skill_sources(index: &Index, manages: bool, stale: bool, now: u64) -> Vec<Value> {
    let mut sources = client_skills::sources(index);
    sources.sort_by_key(|source| (source.is.review.is_none(), source.is.name.to_lowercase()));
    sources
        .into_iter()
        .map(|source| {
            let trouble = source.trouble.as_deref().map(sentence);
            let why = source.why();
            let is_loud = why.is_some() || trouble.is_some();
            let detail = why
                .or_else(|| trouble.clone())
                .unwrap_or_else(|| source.names());
            let mut skills_list: Vec<_> = source.is.skills.iter().collect();
            skills_list.sort_by_key(|skill| (skill.review.is_none(), skill.name.to_lowercase()));
            let skills_json: Vec<Value> = skills_list
                .into_iter()
                .map(|skill| {
                    let is_on = matches!(skill.is, SkillIsNow::On | SkillIsNow::Coming);
                    let says = client_skills::says(skill);
                    let needs_review = skill.review.is_some();
                    let can_toggle = manages
                        && !stale
                        && !needs_review
                        && skill.is != SkillIsNow::CantBeUsed
                        && (is_on || skill.sum.is_some());
                    let review = (manages && !stale && needs_review)
                        .then(|| skills::ToReview::from_source(&source, skill));
                    json!({
                        "id": skill.id,
                        "name": skill.name,
                        "about": skill.about,
                        "says": says,
                        "sum": skill.sum,
                        "is_on": is_on,
                        "is_downloading": skill.is == SkillIsNow::Coming || skill.is_updating,
                        "needs_review": needs_review,
                        "can_toggle": can_toggle,
                        "cant_use": skill.is == SkillIsNow::CantBeUsed && !needs_review,
                        "review": review,
                    })
                })
                .collect();
            let owner = match &source.is.from {
                SkillOrigin::Connector(ToolOwner::Connector(id)) => Some(json!({
                    "kind": "connector",
                    "id": id.to_string(),
                    "label": "Open connector",
                })),
                SkillOrigin::Connector(ToolOwner::Extension(id)) => Some(json!({
                    "kind": "extension",
                    "id": id.to_string(),
                    "label": "Open extension",
                })),
                SkillOrigin::Repository(_) => None,
            };
            let how_many = source.how_many();
            let aloud = [
                Some(source.is.name.as_str()),
                source.only_for.as_deref(),
                Some(how_many.as_str()),
                Some(detail.as_str()),
            ]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
            json!({
                "id": source.is.from.to_string(),
                "name": source.is.name,
                "icon": source_icon(&source.icon),
                "only_for": source.only_for,
                "detail": detail,
                "is_loud": is_loud,
                "how_many": how_many,
                "on_count": source.is.how_many_on(),
                "total_count": source.is.skills.len(),
                "needs_you": source.is.review.is_some() && manages && !stale,
                "is_reading": source.is_reading,
                "trouble": trouble,
                "checked": source.checked(now),
                "has_more": source.is.has_more,
                "takes_all": source.is.takes_all,
                "is_trusted": source.is.is_trusted,
                "search": is_many(source.is.skills.len()),
                "owner": owner,
                "skills": skills_json,
                "aloud": aloud,
            })
        })
        .collect()
}

fn extension_kind(index: &Index, id: &str, about: &ExtensionSummary) -> &'static str {
    if about.agent.is_some() {
        "Agent"
    } else if about.provider.is_some() {
        "Provider"
    } else if about.account.is_some() {
        "Service"
    } else if !about.pages.is_empty()
        || index.views.iter().flatten().any(|place| {
            place.extension == id
                && matches!(
                    place.inside,
                    Inside::Account | Inside::Project | Inside::Thread
                )
        })
    {
        "Panel"
    } else {
        "Tool"
    }
}

pub fn extensions(index: &Index, its: &Services) -> Vec<Value> {
    let (manages, stale) = (its.may(Scope::Manage), its.stale);
    let all_pages = Pages::of(index, None);
    let mut rows: Vec<(bool, bool, String, Value)> = index
        .state
        .extension_ids()
        .filter(|id| index.state.shows(id) && index.state.has_on(id))
        .filter_map(|id| {
            let about = index.state.about(id)?;
            let ext_id: ExtensionId = id.parse().ok()?;
            let owner = ToolOwner::Extension(ext_id);
            let connector_row = connectors::row_of(index, owner);
            let ext_state = index.extension(id);
            let kind = extension_kind(index, id, &about);
            let mut problems = connector_row
                .as_ref()
                .map(|row| its.problems(row).to_vec())
                .unwrap_or_default();
            if let Some(why) = &ext_state.works_nowhere {
                problems.push(sentence(why));
            }
            let account = connector_row.as_ref().map(|row| account_view(row, its));
            let signs_in = connector_row.as_ref().is_some_and(services::signs_in);
            let cant_sign_in = about
                .account
                .as_ref()
                .is_some_and(|account| !account.can_sign_in);
            let sign_in_needs_attention = connectors::state(index, owner)
                .map(|state| state.sign_in_needs_attention(cant_sign_in))
                .unwrap_or_else(|| {
                    connector_row
                        .as_ref()
                        .is_some_and(|row| row.waits_for_a_sign_in() && !row.was_never_signed_in)
                });
            let is_setting_up = ext_state.needs_setup
                && ext_state.chosen().any(|(_, device)| {
                    device
                        .setting_up
                        .is_some_and(|setup| setup.is == SetupIs::Working)
                });
            let needs_setup = ext_state.needs_setup && !is_setting_up;
            let sign_in_actionable = sign_in_needs_attention && manages && !stale && signs_in;
            let needs_you = !stale && (sign_in_actionable || needs_setup);
            let mark = if !stale && (sign_in_needs_attention || needs_setup) {
                Some("needs_you")
            } else if !problems.is_empty() && !stale {
                Some("failed")
            } else {
                None
            };
            let subtitle = if sign_in_needs_attention {
                connector_row
                    .as_ref()
                    .and_then(|row| row.wants_sign_in)
                    .unwrap_or("Needs sign-in")
                    .to_owned()
            } else if let Some(words) = connector_row
                .as_ref()
                .and_then(|row| row.wants_sign_in)
                .filter(|_| !sign_in_needs_attention)
            {
                words.to_owned()
            } else if is_setting_up {
                "Setting up".to_owned()
            } else if needs_setup {
                "Needs setup".to_owned()
            } else if let Some(problem) = problems.first() {
                problem.clone()
            } else if let Some(row) = &connector_row {
                row.way_in.words.clone()
            } else {
                kind.to_owned()
            };
            let setup_note = needs_setup.then_some("Set up this extension in the desktop app.");
            let host = connector_row
                .as_ref()
                .and_then(|row| row.host.clone())
                .or_else(|| about.account.as_ref().map(|acc| acc.at.clone()));
            let used_in = index
                .state
                .used_in(owner)
                .map(|scope| scope.words(&index.state));
            let related_profiles: Vec<Value> = provider_keys::with_extension(&index.state, id)
                .into_iter()
                .map(|(pid, profile)| {
                    let canonical = profiles::listed_as(&index.state, pid);
                    json!({
                        "id": canonical,
                        "name": profile.name,
                    })
                })
                .collect();
            let pages: Vec<Value> = if index.state.has_use_for_a_page(ext_id, Inside::Account) {
                all_pages
                    .all_of_account(ext_id)
                    .map(|page| {
                        json!({
                            "extension": ext_id,
                            "page": page.page,
                            "name": page.name,
                            "icon": icon_or_puzzle(&page.icon),
                        })
                    })
                    .collect()
            } else {
                vec![]
            };
            let skills = linked_skills(index, owner, manages, stale);
            let name = index.state.extension_name(id);
            let aloud = [Some(name.as_str()), Some(subtitle.as_str())]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            let value = json!({
                "id": id,
                "owner": owner,
                "name": name,
                "icon": icon_or_puzzle(about.icon.as_deref().unwrap_or("")),
                "kind": kind,
                "is_experimental": about.is_experimental,
                "host": host,
                "subtitle": subtitle,
                "used_in": used_in,
                "mark": mark,
                "needs_you": needs_you,
                "account": account,
                "setup_note": setup_note,
                "problems": problems,
                "profiles": related_profiles,
                "pages": pages,
                "skills": skills,
                "aloud": aloud,
            });
            Some((!needs_you, problems.is_empty(), name.to_lowercase(), value))
        })
        .collect();
    rows.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    rows.into_iter().map(|(.., value)| value).collect()
}

pub struct SummaryInputs<'a> {
    pub devices: &'a [DeviceInfo],
    pub profiles: &'a [Value],
    pub connectors: &'a [Value],
    pub skill_sources: &'a [Value],
    pub extensions: &'a [Value],
    pub manages: bool,
    pub stale: bool,
    pub notify_finished: bool,
}

pub fn summary(inputs: SummaryInputs<'_>) -> Value {
    let SummaryInputs {
        devices,
        profiles,
        connectors,
        skill_sources,
        extensions,
        manages,
        stale,
        notify_finished,
    } = inputs;
    let on_skills: u64 = skill_sources
        .iter()
        .filter_map(|source| source["on_count"].as_u64())
        .sum();
    let total_skills: u64 = skill_sources
        .iter()
        .filter_map(|source| source["total_count"].as_u64())
        .sum();
    let skills_say = if total_skills == 0 {
        String::new()
    } else {
        format!("{on_skills} of {total_skills}")
    };
    let skills_search_count: usize = skill_sources
        .iter()
        .map(|source| source["total_count"].as_u64().unwrap_or(0).max(1) as usize)
        .sum();
    let devices_needs_you = !stale && devices.iter().any(|it| it.mark == Some(State::NeedsYou));
    let profiles_needs_you = !stale && manages && profiles.iter().any(|p| p["needs_you"] == true);
    let connectors_needs_you =
        !stale && manages && connectors.iter().any(|c| c["needs_you"] == true);
    let skills_needs_you =
        !stale && manages && skill_sources.iter().any(|s| s["needs_you"] == true);
    let extensions_needs_you = !stale && extensions.iter().any(|e| e["needs_you"] == true);
    json!({
        "notify_finished": notify_finished,
        "devices_needs_you": devices_needs_you,
        "profiles_needs_you": profiles_needs_you,
        "connectors_needs_you": connectors_needs_you,
        "skills_needs_you": skills_needs_you,
        "skills_say": skills_say,
        "extensions_needs_you": extensions_needs_you,
        "search_devices": is_many(devices.len()),
        "search_profiles": is_many(profiles.len()),
        "search_connectors": is_many(connectors.len()),
        "search_skills": is_many(skills_search_count),
        "search_extensions": is_many(extensions.len()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client_mock::{Mock, Pacing, Scenario};

    #[test]
    fn prefs_persist_and_default_to_notify_finished() {
        let dir = meh_testing::TestDir::new();
        let file = prefs_file(&dir);
        let mut prefs = Prefs::load(file.clone());
        assert!(!prefs.finishes_quietly());

        prefs.set_finishes_quietly(true).unwrap();
        assert!(prefs.finishes_quietly());

        let reloaded = Prefs::load(file);
        assert!(reloaded.finishes_quietly());
    }

    #[tokio::test]
    async fn connectors_and_summary_surface_sign_in_needs_only_when_manages() {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        let index = link.index().await.unwrap();

        let with_manage = connectors(&index, &Services::for_a_phone());
        assert!(!with_manage.is_empty());
        let linear = with_manage
            .iter()
            .find(|c| c["name"] == "Linear")
            .expect("Linear connector");
        assert_eq!(linear["mark"], "needs_you");
        assert_eq!(linear["needs_you"], true);
        assert_eq!(linear["account"]["main"]["words"], "Sign in again");

        let without_manage = connectors(&index, &Services::that_only_reads());
        let linear_ro = without_manage
            .iter()
            .find(|c| c["name"] == "Linear")
            .expect("Linear connector");
        assert_eq!(linear_ro["needs_you"], false);
        assert_eq!(linear_ro["account"]["main"], Value::Null);
        assert_eq!(
            linear_ro["account"]["desktop_note"],
            "Sign in from the desktop app."
        );
    }

    #[test]
    fn skill_sources_mark_running_changed_skills_and_respect_manages() {
        use meh_link::shared::Skills;

        let mut index = Index::default();
        let repo = "acme/tools".to_owned();
        let from = SkillOrigin::Repository(repo.clone());
        index.state.skills.insert(repo, Skills::default());
        let source_json = json!({
            "from": from,
            "name": "acme/tools",
            "takes_all": true,
            "review": {"is": {"why": "has_changed"}, "first": "deploy", "count": 1},
            "skills": [
                {
                    "id": "deploy",
                    "name": "deploy",
                    "about": "Ship it",
                    "is": "on",
                    "sum": "sum2",
                    "was_on": true,
                    "review": {"why": "has_changed"},
                },
                {
                    "id": "lint",
                    "name": "lint",
                    "about": "Check style",
                    "is": "on",
                    "sum": "sum1",
                    "was_on": true,
                },
                {
                    "id": "draft",
                    "name": "draft",
                    "about": "Draft notes",
                    "is": "off",
                    "sum": "sum3",
                },
            ],
        });
        index
            .skill_sources
            .push(serde_json::from_value(source_json).unwrap());

        let sources = skill_sources(&index, true, false, 100);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["needs_you"], true);
        assert_eq!(sources[0]["takes_all"], true);
        assert_eq!(sources[0]["how_many"], "2 of 3");
        let list = sources[0]["skills"].as_array().unwrap();
        assert_eq!(list[0]["id"], "deploy");
        assert_eq!(list[0]["review"]["is_on"], true);
        assert_eq!(list[0]["review"]["has_changed"], true);
        assert_eq!(list[0]["can_toggle"], false);
        assert_eq!(list[1]["id"], "draft");
        assert_eq!(list[1]["can_toggle"], true);
        assert_eq!(list[2]["id"], "lint");
        assert_eq!(list[2]["can_toggle"], true);

        let ro = skill_sources(&index, false, false, 100);
        assert_eq!(ro[0]["needs_you"], false);
        for item in ro[0]["skills"].as_array().unwrap() {
            assert_eq!(item["can_toggle"], false);
            assert_eq!(item["review"], Value::Null);
        }
    }

    #[test]
    fn set_skill_request_pins_checksum_and_rejects_review_required() {
        use meh_link::shared::Skills;

        let mut index = Index::default();
        let repo = "acme/tools".to_owned();
        let from = SkillOrigin::Repository(repo.clone());
        index.state.skills.insert(repo, Skills::default());
        let source_json = json!({
            "from": from,
            "name": "acme/tools",
            "skills": [
                {
                    "id": "draft",
                    "name": "draft",
                    "about": "Draft notes",
                    "is": "off",
                    "sum": "sum-v2",
                },
                {
                    "id": "deploy",
                    "name": "deploy",
                    "about": "Ship it",
                    "is": "off",
                    "sum": "sum-review",
                    "review": {"why": "is_new"},
                },
                {
                    "id": "lint",
                    "name": "lint",
                    "about": "Check style",
                    "is": "on",
                    "sum": "sum-on",
                },
            ],
        });
        index
            .skill_sources
            .push(serde_json::from_value(source_json).unwrap());

        let stale = set_skill_request(&index, &from, "draft", true, Some("sum-v1"));
        assert!(stale.is_err(), "stale checksum must be rejected");
        let missing = set_skill_request(&index, &from, "draft", true, None);
        assert!(missing.is_err(), "missing checksum must be rejected");
        let needs_review = set_skill_request(&index, &from, "deploy", true, Some("sum-review"));
        assert!(
            needs_review.is_err(),
            "skill awaiting review must be rejected"
        );

        let ok_on = set_skill_request(&index, &from, "draft", true, Some("sum-v2")).unwrap();
        assert_eq!(ok_on.yes.get("draft").map(String::as_str), Some("sum-v2"));
        assert!(ok_on.off.is_empty());

        let ok_off = set_skill_request(&index, &from, "lint", false, None).unwrap();
        assert!(ok_off.off.contains("lint"));
        assert!(ok_off.yes.is_empty());
    }

    #[test]
    fn a_sign_in_thats_only_in_the_desktops_menu_is_the_main_button_and_connectors_show_problems() {
        use meh_link::{
            api::connectors::{Act as ApiAct, ConnectorState, Trouble, WayIn as ApiWayIn},
            shared::{Connector, McpServer, ProjectScope},
        };
        use meh_proto::id::ConnectorId;

        let mut index = Index::default();
        let anon_id = ConnectorId::made_at(1);
        index.state.connectors.insert(
            anon_id,
            Connector {
                name: "Docs".into(),
                server: McpServer::Http {
                    url: "https://docs.example.com/mcp".into(),
                    secrets: Default::default(),
                    sign_in: false,
                },
                used_in: ProjectScope::default(),
            },
        );
        index.connectors.insert(
            anon_id,
            ConnectorState {
                way_in: ApiWayIn::Nothing,
                can: vec![ApiAct::SignIn],
                ..ConnectorState::default()
            },
        );

        let broken_id = ConnectorId::made_at(2);
        index.state.connectors.insert(
            broken_id,
            Connector {
                name: "Broken".into(),
                server: McpServer::Http {
                    url: "https://broken.example.com/mcp".into(),
                    secrets: Default::default(),
                    sign_in: false,
                },
                used_in: ProjectScope::default(),
            },
        );
        index.connectors.insert(
            broken_id,
            ConnectorState {
                way_in: ApiWayIn::Nothing,
                trouble: vec![Trouble {
                    what: "connection timed out".into(),
                    on: vec![],
                    names_a_program: false,
                }],
                ..ConnectorState::default()
            },
        );

        let rows = connectors(&index, &Services::for_a_phone());
        let docs = rows.iter().find(|r| r["name"] == "Docs").unwrap();
        assert_eq!(docs["account"]["main"]["words"], "Sign in");

        let broken = rows.iter().find(|r| r["name"] == "Broken").unwrap();
        assert_eq!(broken["mark"], "failed");
        assert!(
            broken["subtitle"]
                .as_str()
                .unwrap()
                .contains("Connection timed out")
        );
        assert!(
            broken["aloud"]
                .as_str()
                .unwrap()
                .contains("Connection timed out")
        );
    }

    #[test]
    fn extensions_match_gateway_attention_and_kind_rules() {
        use meh_link::{
            api::{
                DerivedStates,
                connectors::{Act as ApiAct, ConnectorState, WayIn as ApiWayIn},
                extensions::ExtensionState,
            },
            shared::{AccountSummary, ExtensionSummary},
        };

        let mut index = Index::default();
        let facts = index
            .state
            .extension_facts
            .get_or_insert_with(BTreeMap::new);
        facts.insert(
            "acme".into(),
            ExtensionSummary {
                name: "Acme".into(),
                account: Some(AccountSummary {
                    at: "acme.dev".into(),
                    can_sign_in: true,
                }),
                signs_in: Some(meh_link::shared::SignInInfo {
                    url: "https://acme.dev/mcp".into(),
                    is_needed: true,
                }),
                ..ExtensionSummary::default()
            },
        );
        facts.insert(
            "browser".into(),
            ExtensionSummary {
                name: "Browser".into(),
                ..ExtensionSummary::default()
            },
        );
        index.services.insert(
            "acme".into(),
            ConnectorState {
                way_in: ApiWayIn::NotSignedIn,
                can: vec![ApiAct::SignIn],
                has_answered: false,
                ..ConnectorState::default()
            },
        );
        let mut derived = DerivedStates::default();
        derived.extensions.insert(
            "browser".into(),
            ExtensionState {
                needs_setup: true,
                ..ExtensionState::default()
            },
        );
        index.states = Some(derived);

        let rows = extensions(&index, &Services::for_a_phone());
        let acme = rows.iter().find(|r| r["id"] == "acme").unwrap();
        assert_eq!(acme["kind"], "Service");
        assert_eq!(
            acme["mark"],
            Value::Null,
            "never-answered NotSignedIn extension should not be amber"
        );
        assert_eq!(acme["needs_you"], false);
        assert_eq!(acme["subtitle"], "Not signed in");

        index.services.get_mut("acme").unwrap().has_answered = true;
        let rows_after = extensions(&index, &Services::for_a_phone());
        let acme_after = rows_after.iter().find(|r| r["id"] == "acme").unwrap();
        assert_eq!(acme_after["mark"], "needs_you");
        assert_eq!(acme_after["needs_you"], true);

        let browser = rows.iter().find(|r| r["id"] == "browser").unwrap();
        assert_eq!(browser["kind"], "Tool");
        assert_eq!(browser["mark"], "needs_you");
        assert_eq!(browser["needs_you"], true);
        assert_eq!(browser["subtitle"], "Needs setup");
        assert_eq!(
            browser["setup_note"],
            "Set up this extension in the desktop app."
        );
    }

    #[test]
    fn settings_hub_icons_exist_in_phone_pack() {
        for (_, icon) in meh_client::icons::SHARED {
            crate::tests::assert_drawing(icon);
        }
        for icon in ["mic", "lock", "search"] {
            crate::tests::assert_drawing(icon);
        }
    }
}
