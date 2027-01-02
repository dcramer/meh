use meh_client::{
    artifact_mentions::{self, MentionContext},
    client_state::ClientState,
    skills::{
        Menu, Offers, Source,
        details::{notices, sheet_path, shown_path, since},
        source,
    },
};
use meh_link::{
    api::{
        Index, OffSkill, Whose,
        connector_skills::{FileToReview, SkillToReview},
        skill_sources::{ReadSkill, SetSkills, SkillIsNow, SourceSkill},
    },
    shared::SkillOrigin,
};
use meh_phone_api::ReviewableSkill;
use serde::Deserialize;
use serde_json::{Value, json};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ReviewableSkill")]
pub struct ToReview {
    from: SkillOrigin,
    skill: ReviewableSkill,
}

impl TryFrom<ReviewableSkill> for ToReview {
    type Error = <SkillOrigin as TryFrom<String>>::Error;

    fn try_from(skill: ReviewableSkill) -> Result<Self, Self::Error> {
        let from = SkillOrigin::try_from(skill.from.clone())?;
        Ok(Self { from, skill })
    }
}

fn reviewable_offer(index: &Index, off: &OffSkill) -> ReviewableSkill {
    let source = source(index, &off.from);
    let (before, name) = off.name.rsplit_once(':').unwrap_or(("", &off.name));
    let takes_all = source.as_ref().is_some_and(|its| its.is.takes_all);
    ReviewableSkill {
        from: off.from.to_string(),
        id: off.id.clone(),
        name: name.to_owned(),
        has_changed: off.was_on,
        is_on: false,
        takes_all,
        source: source.map_or_else(|| before.to_owned(), |its| its.is.name),
    }
}

pub fn reviewable(source: &Source, skill: &SourceSkill) -> ReviewableSkill {
    ReviewableSkill {
        from: source.is.from.to_string(),
        id: skill.id.clone(),
        name: skill.name.clone(),
        source: source.is.name.clone(),
        has_changed: skill.was_ever_approved(),
        is_on: skill.is == SkillIsNow::On,
        takes_all: source.is.takes_all,
    }
}

impl ToReview {
    pub fn reads(&self) -> ReadSkill {
        ReadSkill {
            from: self.from.clone(),
            id: self.skill.id.clone(),
        }
    }

    pub fn turns_on(&self, sum: String) -> SetSkills {
        SetSkills {
            from: self.from.clone(),
            yes: [(self.skill.id.clone(), sum)].into(),
            off: [].into(),
        }
    }

    pub fn turns_off(&self) -> SetSkills {
        SetSkills {
            from: self.from.clone(),
            yes: [].into(),
            off: [self.skill.id.clone()].into(),
        }
    }

    fn title(&self, is: &SkillToReview) -> String {
        match self.skill.has_changed {
            true if is.is_a_new_version() => {
                format!("Approve the new version of {}?", self.skill.name)
            }
            true => format!("Approve {} again?", self.skill.name),
            false => format!("Turn on {}?", self.skill.name),
        }
    }

    fn about(&self) -> String {
        format!(
            "From {}. Agents follow its instructions and run its scripts without asking.",
            self.skill.source
        )
    }
}

fn files(files: &[FileToReview]) -> Vec<Value> {
    match files {
        [only] if since(only).is_none() => vec![],
        files => {
            let files = files.iter();
            let files = files.map(|file| {
                json!({
                    "path": shown_path(&file.path),
                    "since": since(file),
                    "notes": file.notes(),
                })
            });
            files.collect()
        }
    }
}

pub fn read(
    offers: &mut Offers,
    board: &ClientState,
    of: Option<Whose>,
    mention_context: Option<MentionContext>,
    text: &str,
    cursor: usize,
) -> Value {
    let place = of.as_ref().and_then(|of| offers.place(of, text, cursor));
    let named = place.zip(of);
    let naming = named.as_ref().map(|(place, of)| (of.clone(), place.start));
    offers.follow(board, naming);
    if let Some((place, of)) = named {
        let menu = offers.menu(&of, text, cursor);
        return shown(&board.index, place, menu.as_ref());
    }
    if let Some(ctx) = mention_context
        && let Some(mentions) = artifact_mentions::menu(&board.index, ctx, text, cursor)
    {
        let choices: Vec<Value> = mentions
            .choices
            .iter()
            .map(|choice| {
                json!({
                    "name": choice.name,
                    "about": choice.scope_label,
                    "from": "",
                    "icon": choice.icon,
                    "written": choice.written,
                    "is_typed": false,
                    "review": null,
                })
            })
            .collect();
        return json!({
            "start": mentions.place.start,
            "end": mentions.place.end,
            "choices": choices,
            "usage": null,
            "likely": if choices.is_empty() { Value::Null } else { json!(0) },
        });
    }
    Value::Null
}

pub fn review(of: &ToReview, is: &SkillToReview) -> Value {
    json!({
        "title": of.title(is),
        "about": of.about(),
        "sum": is.sum,
        "sheet": is.sheet.trim_end(),
        "notices": notices(sheet_path(&is.files), &is.not_shown),
        "files": files(&is.files),
    })
}

fn shown(index: &Index, place: Range<usize>, menu: Option<&Menu>) -> Value {
    let choices = menu.iter().flat_map(|menu| {
        menu.choices.iter().map(|choice| {
            json!({
                "name": choice.name,
                "about": choice.about,
                "from": choice.from,
                "icon": null,
                "written": choice.written,
                "is_typed": choice.is_typed,
                "review": choice.off.as_ref().map(|off| reviewable_offer(index, off)),
            })
        })
    });
    let choices: Vec<_> = choices.collect();
    json!({
        "start": place.start,
        "end": place.end,
        "choices": choices,
        "usage": menu.and_then(|menu| menu.usage.as_ref()).map(|usage| {
            json!({"text": usage.text, "about": usage.about})
        }),
        "likely": menu.and_then(Menu::likely),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::client_state::Stores;
    use meh_link::{
        api::{Listed, SkillsThere},
        shared::Skills,
    };
    use meh_proto::{
        id::{ArtifactId, DeviceId, ProfileId, ProjectId, ThreadId},
        skills::Skill,
    };

    fn whose() -> Whose {
        let thread = ThreadId::made_at(1);
        Whose::Thread { thread }
    }

    fn board() -> ClientState {
        ClientState::new(Stores::memory()).0
    }

    fn offers(of: &Whose) -> Offers {
        let mut offers = Offers::default();
        offers.follow(&board(), Some((of.clone(), 0)));
        let skill = |name: &str| Skill {
            name: format!("acme-skills:{name}"),
            about: format!("What {name} is for."),
            ..Skill::default()
        };
        let there = SkillsThere {
            skills: ["ship", "ship-it"].map(skill).into(),
            ..SkillsThere::default()
        };
        offers.knows(there.into());
        offers
    }

    fn read_at(text: &str, cursor: usize) -> Value {
        let of = whose();
        read(&mut offers(&of), &board(), Some(of), None, text, cursor)
    }

    fn board_with_artifacts(names: &[&str]) -> (ClientState, MentionContext) {
        let mut index = Index::default();
        let (project, thread) = (ProjectId::made_at(1), ThreadId::made_at(2));
        index.state.projects.insert(project, Default::default());
        let summary = meh_testing::thread_summary("Plan", ProfileId::made_at(1), 1);
        let listed = Listed::new(DeviceId::made_at(1), project, summary);
        index.threads.insert(thread, listed);
        for (at, name) in (1..).zip(names) {
            let id = ArtifactId::made_at(at);
            let summary = json!({
                "id": id, "kind": "widget", "owner": thread, "name": name,
                "icon": (*name == "UI").then_some("map"), "latest_version": 1,
                "state_schema_version": 1, "state_rev": 1, "created_at_ms": 1,
                "updated_at_ms": at,
            });
            let summary = serde_json::from_value(summary).expect("an artifact");
            index.artifacts.insert(id, summary);
        }
        let mut board = board();
        board.index.beneath(|its| its.clone_from(&index));
        (board, MentionContext::Thread(thread))
    }

    #[test]
    fn what_a_name_comes_from_is_always_how_it_starts() {
        let all = ["UI", "App", "Dashboard", "Übersicht 🙂"];
        let (board, context) = board_with_artifacts(&all);
        let read_mention = |text: &str| {
            let offers = &mut Offers::default();
            read(offers, &board, None, Some(context), text, text.len())
        };
        let menu = read_mention("See @");
        assert_eq!(names(&menu), ["Übersicht 🙂", "Dashboard", "App", "UI"]);
        let skills = read_at("/sh", 3);
        for menu in [&menu, &skills] {
            for choice in menu["choices"].as_array().expect("choices") {
                let (name, from) = (choice["name"].as_str(), choice["from"].as_str());
                let (name, from) = (name.expect("a name"), from.expect("a start"));
                assert!(name.starts_with(from), "{name} doesn't start with {from}");
            }
        }
        let mut artifacts = board.index.artifacts.values();
        let id = artifacts.find(|its| its.name == "UI").expect("UI").id;
        let choice = json!({
            "name": "UI", "about": "Thread · Plan", "from": "", "icon": "map",
            "written": format!("@UI [artifact:{id}] "), "is_typed": false, "review": null,
        });
        assert_eq!(
            read_mention("See @u"),
            json!({"start": 4, "end": 6, "choices": [choice], "usage": null, "likely": 0})
        );
        assert_eq!(read_mention("@App")["choices"][0]["icon"], "layout-grid");
    }

    fn names(menu: &Value) -> Vec<&str> {
        let choices = menu["choices"].as_array().expect("choices");
        let names = choices.iter().map(|choice| choice["name"].as_str());
        names.map(|name| name.expect("a name")).collect()
    }

    #[test]
    fn a_name_you_type_offers_skills_and_says_where_theyre_written() {
        let menu = read_at("Then $ship-", 11);
        let choice = json!({
            "name": "acme-skills:ship-it", "about": "What ship-it is for.", "from": "acme-skills:",
            "icon": null, "written": "$acme-skills:ship-it ", "is_typed": false, "review": null,
        });
        assert_eq!(
            menu,
            json!({"start": 5, "end": 11, "choices": [choice], "usage": null, "likely": 0})
        );
        let menu = read_at("/sh", 3);
        assert_eq!(names(&menu), ["acme-skills:ship", "acme-skills:ship-it"]);
        let menu = read_at("/ship", 5);
        let typed = [0, 1].map(|at| menu["choices"][at]["is_typed"].clone());
        assert_eq!(typed, [json!(true), json!(false)]);
    }

    #[test]
    fn one_thats_off_comes_with_what_to_review_first() {
        let (of, mut offers) = (whose(), Offers::default());
        offers.follow(&board(), Some((of.clone(), 0)));
        let from = SkillOrigin::Repository("acme/tickets".into());
        let id = "triage";
        let there = json!({"skills": [], "is_all": true, "can_turn_on": [{
            "from": from, "id": id, "name": "acme-tickets:triage", "was_on": true,
        }]});
        let there: SkillsThere = serde_json::from_value(there).expect("skills");
        offers.knows(there.into());
        let mut index = Index::default();
        let its = json!({"from": from, "name": "Acme/tickets", "skills": [{
            "id": id, "name": id, "review": {"why": "again", "because": "it changed"},
        }]});
        let its = serde_json::from_value(its).expect("a source");
        index.skill_sources = vec![its];
        let state = &mut index.state;
        state.skills.insert(from.to_string(), Skills::default());
        let menu = shown(&index, 0..1, offers.menu(&of, "$", 1).as_ref());
        let off = &menu["choices"][0];
        assert_eq!(off["written"], "$acme-tickets:triage ");
        assert_eq!(off["review"]["has_changed"], true);
        let of: ToReview = serde_json::from_value(off["review"].clone()).expect("a skill");
        let is = json!({"sum": "a", "sheet": "Sort it.\n", "files": [
            {"path": "SKILL.md", "not_shown": {"hidden_characters": 1}},
            {"path": "a.sh", "since_last_time": "new"},
            {"path": "a.png", "not_shown": {"is_binary": true}},
        ], "not_shown": {"hidden_characters": 1, "marked_characters": 1}});
        let is = serde_json::from_value(is).expect("what's in it");
        assert_eq!(
            review(&of, &is),
            json!({
                "title": "Approve the new version of triage?",
                "about": "From Acme/tickets. Agents follow its instructions and run its scripts without asking.",
                "sum": "a", "sheet": "Sort it.",
                "notices": ["SKILL.md contains an invisible character. Its position is marked below."],
                "files": [
                    {"path": "SKILL.md", "since": null, "notes": ["Hidden characters"]},
                    {"path": "a.sh", "since": "New", "notes": []},
                    {"path": "a.png", "since": null, "notes": ["Not text"]},
                ],
            })
        );
        let same = json!({"sum": "a", "sheet": "Sort it.", "files": [{"path": "SKILL.md"}]});
        let same = serde_json::from_value(same).expect("what's in it");
        assert_eq!(review(&of, &same)["title"], "Approve triage again?");
        let has_changed = false;
        let skill = ReviewableSkill {
            has_changed,
            ..of.skill
        };
        let of = ToReview { skill, ..of };
        assert_eq!(review(&of, &same)["title"], "Turn on triage?");
    }

    #[test]
    fn places_count_bytes_so_they_hold_after_any_letter() {
        let text = "Ça va 🙂 /ship-";
        let menu = read_at(text, text.len());
        assert_eq!((&menu["start"], &menu["end"]), (&json!(12), &json!(18)));
        assert_eq!(read_at(text, 1), Value::Null, "inside Ç");
        assert_eq!(read_at(text, 99), Value::Null);
    }

    #[test]
    fn enter_picks_only_what_starts_with_what_you_typed() {
        let menu = read_at("Add a route for /it", 19);
        assert_eq!(names(&menu), ["acme-skills:ship-it"]);
        assert_eq!(menu["likely"], Value::Null);
    }

    #[test]
    fn a_name_nothing_matches_is_still_being_typed() {
        let menu = read_at("/nope", 5);
        let nothing = json!({"start": 0, "end": 5, "choices": [], "usage": null, "likely": null});
        assert_eq!(menu, nothing);
        assert_eq!(read_at("/ship it", 8), Value::Null);
        let (one, another) = (whose(), whose());
        let elsewhere = read(&mut offers(&one), &board(), Some(another), None, "/", 1);
        assert_eq!(names(&elsewhere), [""; 0]);
    }
}
