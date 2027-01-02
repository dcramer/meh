use crate::{
    menu::{self, List, Many, Mark, Pick, Row},
    models,
};
use meh_client::{
    compose::{self, Candidate, Place, Start},
    formatting,
    harness::agent_icon,
    id_across_versions, limits, now_ms,
    project_icon::ProjectIcon,
    sign_ins,
    system::{System, device_icon, place_icon},
    target_icon,
};
use meh_link::{api::Index, placement, recent_defaults, shared::Where};
use meh_proto::{
    id::{ProfileId, ProjectId},
    thread::ThreadTarget,
};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Starting {
    target: Option<ThreadTarget>,
    choosing_project: bool,
    start: Start,
    told: Value,
}

impl Starting {
    pub fn project(&self) -> Option<ProjectId> {
        self.target.and_then(|its| its.project())
    }

    pub fn go_to(&mut self, index: &Index, target: impl Into<ThreadTarget>) {
        let target = index.state.resolve_target(target);
        self.start = self.start.for_project(index, target, None);
        self.target = Some(target);
        self.choosing_project = false;
        self.told = Value::Null;
    }

    pub fn choose_project(&mut self) {
        self.start = Start::default();
        self.target = None;
        self.choosing_project = true;
        self.told = Value::Null;
    }

    pub fn again(&mut self, target: ThreadTarget, start: Start) {
        self.start = start;
        self.target = Some(target);
        self.choosing_project = false;
        self.told = Value::Null;
    }

    pub fn pick(&mut self, index: &Index, pick: Pick) {
        match pick {
            Pick::Project { project } => self.go_to(index, project),
            Pick::Device { device } => {
                let on = device.map_or(Where::Anywhere, |id| Where::Computer { id });
                self.start.pick_place(on);
            }
            Pick::Profile { profile } => {
                self.start.pick_profile(profile);
                let chat = self.target.filter(ThreadTarget::is_chat);
                let chat = chat.and_then(|_| index.state.chat_of(profile));
                let chat = chat.map(ThreadTarget::from);
                if let Some(its) = chat.filter(|its| self.target != Some(*its)) {
                    self.go_to(index, its);
                }
            }
            Pick::Model { profile, choice } => {
                self.start.pick_profile(profile);
                self.start.pick_model(choice);
            }
        }
    }

    pub fn find(&self, index: &Index, list: &str, typed: &str) -> Vec<Row> {
        let all = match self.target {
            Some(target) => self.all(index, target),
            None if self.choosing_project => vec![self.projects(index, None)],
            None => vec![],
        };
        menu::find(all, list, typed)
    }

    pub fn in_target(&self, index: &Index, target: ThreadTarget) -> Start {
        match self.target == Some(target) {
            true => self.start.clone(),
            false => Start::usual(index, target, None),
        }
    }

    pub fn news(&mut self, index: &Index) -> Option<Value> {
        let said = match self.target {
            Some(target) => {
                self.start.complete(index, target, None);
                self.view(index, target)
            }
            None if self.choosing_project => self.choosing_view(index),
            None => return None,
        };
        if self.told == said {
            return None;
        }
        self.told.clone_from(&said);
        Some(said)
    }

    fn choosing_view(&self, index: &Index) -> Value {
        let lists = with_a_choice(vec![self.projects(index, None)]);
        json!({
            "heard": "start",
            "project": Value::Null,
            "title": {
                "name": "Choose a project",
                "under": [],
                "said": "Choose a project",
            },
            "lists": lists,
            "notice": Value::Null,
        })
    }

    fn view(&self, index: &Index, target: ThreadTarget) -> Value {
        let lists = self.all(index, target);
        json!({
            "heard": "start",
            "project": id_across_versions(target),
            "title": self.title(index, target, &lists),
            "lists": with_a_choice(lists),
            "notice": compose::notice(index, target, &self.start, now_ms()),
        })
    }

    fn title(&self, index: &Index, target: ThreadTarget, lists: &[List]) -> Value {
        let [name, under @ ..] = lists else {
            return Value::Null;
        };
        let has_profile = under.iter().any(|its| its.name == PROFILE);
        let under = under.iter().map(|its| {
            let mark = (its.name != models::MODEL || !has_profile).then_some(&its.mark);
            json!({"mark": mark, "name": its.says})
        });
        let choice = self.start.profile.zip(self.start.choice(index, target));
        let model = choice.map(|(profile, choice)| formatting::choice(index, profile, &choice));
        let said = lists
            .iter()
            .filter(|its| its.name != models::MODEL)
            .map(|its| its.says.clone());
        json!({
            "name": name.says,
            "mark": &name.mark,
            "under": under.collect::<Vec<_>>(),
            "said": said.chain(model).collect::<Vec<_>>().join(", "),
        })
    }

    fn all(&self, index: &Index, target: ThreadTarget) -> Vec<List> {
        let projects = Some(self.projects(index, Some(target)));
        let device = self.device(index, target);
        let profile = self.profile(index, target);
        let model = self.model(index, target);
        [projects, device, profile, model]
            .into_iter()
            .flatten()
            .collect()
    }

    fn projects(&self, index: &Index, target: Option<ThreadTarget>) -> List {
        let icons = meh_client::project_icon::all(&index.state.projects);
        let mark_of = |target: ThreadTarget| {
            let icon = match target {
                ThreadTarget::Project(id) => icons.get(&id),
                ThreadTarget::Chat(_) => Some(&ProjectIcon::Chat),
                ThreadTarget::Space(_) => None,
            };
            icon.map_or_else(|| Mark::icon(target_icon(target)), Mark::project)
        };
        let row = |id: ProjectId, target: ThreadTarget, name: String, is_chosen: bool| Row {
            mark: mark_of(target),
            name,
            says: String::new(),
            is_refused: false,
            is_chosen,
            pick: Pick::Project { project: id },
        };
        let profile = self.start.profile.filter(|_| self.start.picked.profile);
        let chats = recent_defaults::chats(index, profile);
        let is_chat = target.is_some_and(|its| its.is_chat());
        let chat = chats.map(|id| {
            let name = compose::starts_in(index, id);
            row(id.as_project(), id.into(), name, is_chat)
        });
        let real = compose::projects(index).into_iter();
        let real = real.map(|its| {
            let is_chosen = target.is_some_and(|target| target.is_in(its.id));
            row(its.id, its.id.into(), its.name, is_chosen)
        });
        let rows: Vec<_> = chat.into_iter().chain(real).collect();
        let used = |target: ThreadTarget| {
            let project = match target {
                ThreadTarget::Project(id) => id,
                ThreadTarget::Chat(id) => chats.unwrap_or(id).as_project(),
                ThreadTarget::Space(_) => return None,
            };
            Some(Pick::Project { project })
        };
        let last_used = recent_defaults::each(index, |its| used(its.target));
        let many = Many {
            title: "Projects",
            count: rows.len(),
            last_used: last_used.into_iter().flatten().collect(),
        };
        let (mark, says) = match target {
            Some(target) => (mark_of(target), compose::starts_in(index, target)),
            None => (
                Mark::icon(meh_client::icons::PROJECT),
                "Choose a project".to_owned(),
            ),
        };
        List::new("Project", mark, says, rows).shortened(&many)
    }

    fn device(&self, index: &Index, target: ThreadTarget) -> Option<List> {
        let now = self.start.on.as_ref();
        let [anywhere, _, devices] = compose::places(index, target, None);
        let count = devices.len();
        let pick = |on: &Where| Pick::Device {
            device: match on {
                Where::Computer { id } => Some(*id),
                Where::Anywhere | Where::Tag { .. } => None,
            },
        };
        let icon = |on: &Where| {
            let of = |id| device_icon(index, id, System::of(index, id));
            Mark::icon(place_icon(on, of))
        };
        let row = |place: Place| Row {
            mark: icon(&place.on),
            is_refused: place.refused.is_some(),
            says: place.refused.unwrap_or(place.about),
            is_chosen: now == Some(&place.on),
            pick: pick(&place.on),
            name: place.name,
        };
        let rows: Vec<_> = devices.into_iter().chain(anywhere).map(row).collect();
        let many = Many {
            title: "Devices",
            count,
            last_used: recent_defaults::each(index, |its| Pick::Device {
                device: Some(its.worker),
            }),
        };
        let mark = now.map_or_else(|| Mark::icon(meh_client::icons::DEVICE), icon);
        let says = now.map_or_else(
            || "Choose a device".to_owned(),
            |on| compose::where_name(index, on),
        );
        let has_several = rows.len() > 1;
        has_several.then(|| List::new("Device", mark, says, rows).shortened(&many))
    }

    fn model(&self, index: &Index, target: ThreadTarget) -> Option<List> {
        let profile = self.start.profile?;
        let choice = self.start.choice(index, target)?;
        let offered = self.start.offered(index, target);
        Some(models::list(index, profile, &choice, offered))
    }

    fn profile(&self, index: &Index, target: ThreadTarget) -> Option<List> {
        let now_on = self.start.profile?;
        let now = now_ms();
        let (all, _) = compose::candidates(index, target, self.start.on.as_ref(), now);
        let state = &index.state;
        let suits = |its: &Candidate| {
            let chat = state.chat_of(its.profile).filter(|_| target.is_chat());
            placement::suits(state, chat.map_or(target, ThreadTarget::from), its.profile)
        };
        let suited = all.into_iter().filter(suits).collect();
        Some(profile_list(index, suited, now_on, now))
    }
}

pub fn profile_list(
    index: &Index,
    candidates: Vec<Candidate>,
    now_on: ProfileId,
    now: u64,
) -> List {
    let row = |its: Candidate| Row {
        mark: Mark::icon(agent_icon(its.harness)),
        says: match its.signed_in {
            false => sign_ins::key_refused(index, its.profile)
                .unwrap_or_else(|| "Not signed in on that device".to_owned()),
            true => limits::in_short(&its.room, now),
        },
        is_refused: !its.signed_in,
        is_chosen: its.profile == now_on,
        pick: Pick::Profile {
            profile: its.profile,
        },
        name: its.name,
    };
    let rows: Vec<_> = candidates.into_iter().map(row).collect();
    let many = Many {
        title: "Profiles",
        count: rows.len(),
        last_used: recent_defaults::each(index, |its| Pick::Profile {
            profile: its.summary.profile,
        }),
    };
    let its = index.state.profiles.get(&now_on);
    let icon = its.map_or_else(
        || meh_client::icons::DEVICE.to_owned(),
        |its| agent_icon(its.harness),
    );
    let says = its.map_or_else(String::new, |its| its.name.clone());
    List::new(PROFILE, Mark::icon(icon), says, rows).shortened(&many)
}

const PROFILE: &str = "Profile";

fn with_a_choice(lists: Vec<List>) -> Vec<List> {
    lists.into_iter().filter(List::has_a_choice).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            AgentsThere, WorkerInfo,
            agents::{ModelsOf, Offered},
        },
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile, Project},
    };
    use meh_proto::{
        id::{DeviceId, KeyId, ProfileId},
        profile::{Account, Harness},
        quota::Reading,
    };

    const LAPTOP: &str = "DF7";
    const WORKSTATION: &str = "workstation";

    struct Bench {
        index: Index,
        project: ProjectId,
        laptop: DeviceId,
        workstation: DeviceId,
        profile: ProfileId,
    }

    fn bench() -> Bench {
        let (laptop, workstation) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
        let mut index = Index::default();
        for (id, name) in [(laptop, LAPTOP), (workstation, WORKSTATION)] {
            let device: Device = serde_json::from_value(json!({
                "name": name, "kind": DeviceKind::Computer,
                "key": DeviceKey::generate().public(),
            }))
            .expect("a device");
            index.state.devices.insert(id, device);
            let info = WorkerInfo {
                online: true,
                agents: AgentsThere {
                    profiles: [profile].into(),
                    ..AgentsThere::default()
                },
                ..WorkerInfo::default()
            };
            index.workers.insert(id, info);
        }
        let shared = Project {
            name: "chop".into(),
            remote: Some("git@x:y.git".into()),
            ..Project::default()
        };
        index.state.projects.insert(project, shared);
        let claude = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account: Account::Subscription {
                email: None,
                plan: None,
                organization: None,
            },
            group: None,
        };
        index.state.profiles.insert(profile, claude);
        Bench {
            index,
            project,
            laptop,
            workstation,
            profile,
        }
    }

    fn rows<'a>(said: &'a Value, list: &str) -> &'a Vec<Value> {
        fn within<'a>(lists: &'a Value, name: &str) -> Option<&'a Value> {
            let mut lists = lists.as_array().expect("lists").iter();
            lists.find_map(|list| match list["name"] == name {
                true => Some(&list["rows"]),
                false => within(&list["lists"], name),
            })
        }
        let rows = within(&said["lists"], list).unwrap_or_else(|| panic!("no {list}: {said}"));
        rows.as_array().expect("rows")
    }

    fn names(rows: &[Value]) -> Vec<&str> {
        rows.iter().filter_map(|row| row["name"].as_str()).collect()
    }

    fn chosen<'a>(said: &'a Value, list: &str) -> Vec<&'a str> {
        let rows = rows(said, list).iter();
        let chosen = rows.filter(|row| row["is_chosen"] == true);
        chosen.filter_map(|row| row["name"].as_str()).collect()
    }

    fn lists(said: &Value) -> Vec<&str> {
        names(said["lists"].as_array().expect("lists"))
    }

    fn pick(row: &Value) -> Pick {
        serde_json::from_value(row["pick"].clone()).expect("a pick")
    }

    #[test]
    fn it_offers_every_device_and_runs_on_the_one_you_pick() {
        let mut bench = bench();
        let mut starting = Starting::default();
        assert_eq!(starting.news(&bench.index), None, "no project yet");
        let there = bench.index.workers.get_mut(&bench.workstation).unwrap();
        there.projects.has.insert(bench.project);
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it's new");
        assert_eq!(chosen(&said, "Device"), [WORKSTATION], "it has the folder");
        assert_eq!(said["notice"], Value::Null);
        let title = &said["title"];
        assert_eq!(title["name"], "chop");
        assert_eq!(title["said"], "chop, workstation, Claude, Default model");
        let under = json!([
            {"mark": {"icon": "server"}, "name": WORKSTATION},
            {"mark": {"icon": "agent-claude"}, "name": "Claude"},
            {"mark": null, "name": "Default model"},
        ]);
        assert_eq!(title["under"], under);
        let devices = rows(&said, "Device");
        assert_eq!(names(devices), [WORKSTATION, LAPTOP, "Anywhere"]);
        assert_eq!(devices[2]["mark"], json!({"icon": "globe"}));
        assert_eq!(starting.news(&bench.index), None, "nothing changed");

        starting.pick(&bench.index, pick(&devices[1]));
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(chosen(&said, "Device"), [LAPTOP]);
        let notice = said["notice"].as_str().expect("it says it clones");
        assert!(notice.contains("clone it there first"), "{notice}");
        let start = starting.in_target(&bench.index, bench.project.into());
        assert_eq!(start.on, Some(Where::Computer { id: bench.laptop }));
        assert_eq!(start.profile, Some(bench.profile));

        starting.pick(&bench.index, pick(&devices[2]));
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(chosen(&said, "Device"), ["Anywhere"]);
    }

    #[test]
    fn an_agent_without_a_model_has_a_line_that_turns_one_on() {
        let mut bench = bench();
        let (claude, codex) = (bench.profile, ProfileId::made_at(2));
        let key = KeyId::made_at(1);
        for (id, harness) in [(claude, Harness::ClaudeCode), (codex, Harness::Codex)] {
            let its = Profile {
                name: "OpenRouter".into(),
                harness,
                account: Account::at_provider("openrouter", key, "sk-or-4f2a"),
                group: None,
            };
            bench.index.state.profiles.insert(id, its);
        }
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it's new");
        assert_eq!(lists(&said), ["Device", "Model"], "no agent can start");
        let model = &said["lists"][1];
        assert_eq!(model["says"], "Choose models");
        let turns_on = json!({"key": key, "name": "OpenRouter"});
        assert_eq!(model["turns_on"], turns_on);

        let mut picked = Starting::default();
        picked.go_to(&bench.index, bench.project);
        picked.pick(&bench.index, Pick::Profile { profile: claude });
        let some = Offered {
            model: serde_json::from_value(json!({
                "id": "gpt", "name": "GPT", "description": "", "efforts": [],
                "default_effort": null, "is_default": false,
            }))
            .expect("a model"),
            only_on: None,
        };
        let its = ModelsOf {
            said_by: [].into(),
            all: vec![some],
        };
        bench.index.models.insert(codex, its);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(lists(&said), ["Device"], "it moved to the one that can");
        let start = starting.in_target(&bench.index, bench.project.into());
        assert_eq!(start.profile, Some(codex));

        let said = picked.news(&bench.index).expect("it changed");
        assert_eq!(lists(&said), ["Device", "Profile", "Model"], "a pick stays");
        assert_eq!(names(rows(&said, "Profile")), ["OpenRouter"]);
        assert_eq!(chosen(&said, "Profile"), [""; 0]);
        picked.pick(&bench.index, pick(&rows(&said, "Profile")[0]));
        let said = picked.news(&bench.index).expect("it changed");
        assert_eq!(lists(&said), ["Device"]);
    }

    #[test]
    fn it_says_whats_left_of_each_profile_and_when_the_picked_one_is_out() {
        let mut bench = bench();
        let (work, home) = (bench.profile, ProfileId::made_at(2));
        let another = bench.index.state.profiles[&work].clone();
        let another = Profile {
            name: "Home".into(),
            ..another
        };
        bench.index.state.profiles.insert(home, another);
        for info in bench.index.workers.values_mut() {
            info.agents.profiles.insert(home);
            info.projects.has.insert(bench.project);
        }
        let used = |used_percent| Reading {
            limit: String::new(),
            name: None,
            window: "5-hour".into(),
            used_percent,
            resets_at_ms: Some(now_ms() + 3_600_000),
            as_of_ms: now_ms(),
        };
        bench.index.quotas.insert(work, vec![used(38.0)]);
        bench.index.quotas.insert(home, vec![used(100.0)]);
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        starting.pick(&bench.index, Pick::Profile { profile: work });
        let said = starting.news(&bench.index).expect("it's new");
        let all = rows(&said, "Profile");
        assert_eq!(names(all), ["Claude", "Home"]);
        assert_eq!(all[0]["says"], "62%");
        let out = all[1]["says"].as_str().expect("words");
        assert!(out.starts_with("Out until "), "{out}");
        assert_eq!(said["notice"], Value::Null);

        starting.pick(&bench.index, Pick::Profile { profile: home });
        let said = starting.news(&bench.index).expect("it changed");
        let notice = said["notice"].as_str().expect("a notice");
        assert!(
            notice.starts_with("Home is out of usage until "),
            "{notice}"
        );
        assert!(notice.ends_with("or pick another profile."), "{notice}");
    }

    #[test]
    fn with_one_of_something_its_row_is_left_out() {
        let mut bench = bench();
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it's new");
        assert_eq!(lists(&said), ["Device"], "one project, model and profile");
        bench.index.workers.remove(&bench.laptop);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(lists(&said), [""; 0]);
        assert_eq!(said["title"]["said"], "chop, Claude, Default model");
        bench.index.state.settle(1);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(lists(&said), ["Project"], "it can have no project");
    }

    #[test]
    fn a_thread_can_have_no_project_and_its_profile_says_where_that_is() {
        let (mut bench, codex) = with_two_profiles();
        let its = bench.index.state.profiles.get_mut(&codex).unwrap();
        its.group = Some("Work".into());
        bench.index.state.settle(1);
        let here = bench.index.workers.get_mut(&bench.laptop).unwrap();
        here.threads.knows_chats = true;
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        starting.pick(&bench.index, on(bench.laptop));
        let said = starting.news(&bench.index).expect("it's new");
        let projects = rows(&said, "Project");
        assert_eq!(names(projects), ["Chat", "chop"], "not one a group");
        assert_eq!(
            projects[0]["mark"],
            json!({"project_icon": {"type": "chat"}})
        );

        starting.pick(&bench.index, pick(&projects[0]));
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(said["title"]["name"], "Chat");
        assert_eq!(chosen(&said, "Project"), ["Chat"]);
        let state = &bench.index.state;
        assert_eq!(said["project"], json!(state.chat_of(bench.profile)));

        let profiles = rows(&said, "Profile").iter();
        let its = profiles.clone().find(|row| row["name"] == "Codex");
        starting.pick(&bench.index, pick(its.expect("the other group's")));
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(chosen(&said, "Profile"), ["Codex"]);
        assert_eq!(chosen(&said, "Project"), ["Chat"]);
        assert_eq!(said["project"], json!(state.chat_of(codex)));
    }

    #[test]
    fn a_model_is_kept_while_you_start_and_says_which_device_has_it() {
        let mut bench = bench();
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        let model = |id: &str, name: &str, only_on: Option<DeviceId>| Offered {
            model: serde_json::from_value(json!({
                "id": id, "name": name, "description": "", "efforts": [],
                "default_effort": null, "is_default": only_on.is_none(),
            }))
            .expect("a model"),
            only_on: only_on.map(|id| [id].into()),
        };
        let models = ModelsOf {
            said_by: [bench.laptop, bench.workstation].into(),
            all: vec![
                model("opus", "Opus", None),
                model("early", "Early", Some(bench.workstation)),
            ],
        };
        bench.index.models.insert(bench.profile, models);
        starting.pick(&bench.index, Pick::Device { device: None });
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(chosen(&said, "Model"), ["Opus"]);
        let early = &rows(&said, "Model")[1];
        assert_eq!(early["says"], WORKSTATION);

        starting.pick(&bench.index, pick(early));
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(chosen(&said, "Model"), ["Early"]);
    }

    fn on(device: DeviceId) -> Pick {
        let device = Some(device);
        Pick::Device { device }
    }

    fn with_two_profiles() -> (Bench, ProfileId) {
        let mut bench = bench();
        let codex = ProfileId::made_at(2);
        let second = Profile {
            name: "Codex".into(),
            harness: Harness::Codex,
            ..bench.index.state.profiles[&bench.profile].clone()
        };
        bench.index.state.profiles.insert(codex, second);
        let here = bench.index.workers.get_mut(&bench.laptop).unwrap();
        here.agents.profiles.insert(codex);
        let model = |id: &str, efforts: &[&str]| Offered {
            model: serde_json::from_value(json!({
                "id": id, "name": id, "description": "", "efforts": efforts,
                "default_effort": "low", "is_default": false,
            }))
            .expect("a model"),
            only_on: None,
        };
        let all = [
            (
                bench.profile,
                vec![model("Both", &["low", "high"]), model("Opus", &["low"])],
            ),
            (
                codex,
                vec![model("Both", &["low", "high"]), model("GPT", &["low"])],
            ),
        ];
        for (profile, all) in all {
            let said_by = [bench.laptop, bench.workstation].into();
            let its = ModelsOf { said_by, all };
            bench.index.models.insert(profile, its);
        }
        (bench, codex)
    }

    #[test]
    fn picking_a_profile_brings_its_usual_model() {
        let (bench, codex) = with_two_profiles();
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        starting.pick(&bench.index, on(bench.laptop));
        let said = starting.news(&bench.index).expect("it's new");
        assert_eq!(lists(&said), ["Device", "Profile", "Model"]);
        assert_eq!(names(rows(&said, "Model")), ["Both", "Opus"]);
        assert_eq!(names(rows(&said, "Profile")), ["Claude", "Codex"]);
        let high = &rows(&said, "Effort")[1];
        assert_eq!(high["mark"], json!({"full": 2, "of": 2}));
        starting.pick(&bench.index, pick(high));
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(said["title"]["under"][2]["name"], "Both High");
        assert_eq!(rows(&said, "Model")[1]["says"], "No high effort");

        starting.pick(&bench.index, pick(&rows(&said, "Profile")[1]));
        let start = starting.in_target(&bench.index, bench.project.into());
        assert_eq!(start.profile, Some(codex));
        let said = starting.news(&bench.index).expect("one change says both");
        assert_eq!(names(rows(&said, "Model")), ["Both", "GPT"]);
        assert_eq!(chosen(&said, "Profile"), ["Codex"]);
        let mark = json!({"icon": "agent-codex"});
        assert_eq!(rows(&said, "Model")[0]["mark"], mark);
        assert_eq!(said["title"]["said"], "chop, DF7, Codex, Both, low effort");
        assert_eq!(starting.news(&bench.index), None, "and it's done");
    }

    #[test]
    fn a_profile_that_isnt_signed_in_there_says_so() {
        let (bench, _) = with_two_profiles();
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        starting.pick(&bench.index, on(bench.workstation));
        let said = starting.news(&bench.index).expect("it's new");
        let says = rows(&said, "Profile").iter();
        let says: Vec<_> = says.map(|it| (&it["is_refused"], &it["says"])).collect();
        let (yes, no) = (json!(false), json!(true));
        let why = json!("Not signed in on that device");
        assert_eq!(says, [(&yes, &json!("")), (&no, &why)]);
    }

    #[test]
    fn of_twenty_devices_it_shows_five_and_finds_the_rest() {
        let mut bench = bench();
        let laptop = bench.index.workers[&bench.laptop].clone();
        let device = bench.index.state.devices[&bench.laptop].clone();
        for at in 3..21 {
            let id = DeviceId::made_at(at);
            let mut its = device.clone();
            its.name = format!("build-{at:02}");
            bench.index.state.devices.insert(id, its);
            bench.index.workers.insert(id, laptop.clone());
        }
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        starting.pick(&bench.index, on(bench.workstation));
        let said = starting.news(&bench.index).expect("it's new");
        let front = names(rows(&said, "Device"));
        assert_eq!((front.len(), front[0]), (5, WORKSTATION));
        let device = &said["lists"][0]["all"];
        assert_eq!(device["name"], "All devices");
        assert_eq!(device["count"], 20);
        let found = starting.find(&bench.index, "Device", "build 07");
        let found: Vec<_> = found.iter().map(|row| &*row.name).collect();
        assert_eq!(found, ["build-07"]);
        let anywhere = starting.find(&bench.index, "Device", "any");
        assert_eq!(anywhere.len(), 1, "also where it doesn't matter");
    }

    #[test]
    fn a_device_that_is_off_says_so_and_another_project_starts_afresh() {
        let mut bench = bench();
        bench.index.workers.get_mut(&bench.laptop).unwrap().online = false;
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it's new");
        let mut devices = rows(&said, "Device").iter();
        let off = devices.find(|it| it["name"] == LAPTOP).unwrap();
        assert_eq!(
            (&off["is_refused"], &off["says"]),
            (&json!(false), &json!("Offline")),
            "its thread waits for it"
        );
        let other = ProjectId::made_at(9);
        assert_eq!(
            starting.in_target(&bench.index, other.into()),
            Start::usual(&bench.index, other, None)
        );
    }
}
