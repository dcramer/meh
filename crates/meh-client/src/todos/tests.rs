use super::*;
use crate::notifications::news;
use meh_link::{
    api::{
        WorkerInfo,
        members::Question,
        skill_sources::{Review, SkillSource, SourceSkill, ToReview},
        updates::{Act, UpdateState},
    },
    habitat::{HabitatKind, SandboxAvailability},
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Connector, Device, McpServer, Profile, ProjectScope, SkillOrigin, Skills},
};
use meh_proto::{
    extension::{ExtensionId, InstalledExtension, Package},
    id::{ConnectorId, KeyId},
    profile::Account,
    thread::State,
};

struct Home {
    index: Index,
    devices: Vec<DeviceId>,
    own: DeviceId,
    claude: ProfileId,
}

impl Home {
    fn new(devices: &[&str]) -> Self {
        let mut index = Index::default();
        let mut all = vec![];
        for (at, name) in devices.iter().enumerate() {
            let id = DeviceId::made_at(at as u64);
            all.push(id);
            let key = DeviceKey::generate().public();
            let its = Device::new((*name).into(), DeviceKind::Computer, key);
            index.state.devices.insert(id, its);
            index.workers.insert(id, WorkerInfo::default());
        }
        let claude = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let profile = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        index.state.profiles.insert(claude, profile);
        Self {
            index,
            devices: all,
            own: DeviceId::made_at(90),
            claude,
        }
    }

    fn wants(&mut self, whats: impl IntoIterator<Item = What>) {
        let todo = |what| Todo {
            what,
            since_ms: 5,
            is_put_off: false,
            runs_nothing: false,
            isnt_installed: false,
        };
        self.index.todos.extend(whats.into_iter().map(todo));
    }

    fn signs_in_on(&self, devices: std::ops::Range<usize>) -> Vec<What> {
        let on = self.devices[devices].iter().map(|id| SignInTo::Profile {
            profile: self.claude,
            on: Some(*id),
        });
        on.map(What::SignIn).collect()
    }

    fn all_about(&self, about: TrustAlert) -> Vec<What> {
        let all = self.devices.iter();
        all.map(|id| What::Device { device: *id, about }).collect()
    }

    fn is_asked_about_itself(&mut self, about: TrustAlert) {
        self.index.questions.push(Question {
            device: self.own,
            about,
            since_ms: 5,
            answers: vec![],
        });
    }

    fn can_all_update(&mut self) {
        let can = UpdateState {
            can: Some(Act::Update),
            ..UpdateState::default()
        };
        let all = self.devices.iter().map(|id| (*id, can.clone()));
        self.index.updates = Some(all.collect());
    }

    fn has_linear(&mut self) -> ToolOwner {
        let id = ConnectorId::made_at(1);
        let linear = Connector {
            name: "Linear".into(),
            server: McpServer::Http {
                url: "https://mcp.linear.app/mcp".into(),
                secrets: [].into(),
                sign_in: true,
            },
            used_in: ProjectScope::default(),
        };
        self.index.state.connectors.insert(id, linear);
        id.into()
    }

    fn has_skills(&mut self, from: SkillOrigin, name: &str, is: Review, all: &[&str]) -> What {
        let skill = |name: &&str| SourceSkill {
            id: (*name).to_owned(),
            name: (*name).to_owned(),
            review: Some(is.clone()),
            ..SourceSkill::default()
        };
        let mark = from.as_mark();
        self.index.skill_sources.push(SkillSource {
            from,
            name: name.to_owned(),
            is_trusted: false,
            takes_all: false,
            skills: all.iter().map(skill).collect(),
            has_more: false,
            review: Some(ToReview {
                first: all[0].to_owned(),
                count: all.len() as u64,
                is,
            }),
            waits_since_ms: 1,
            lacks_its_account: false,
        });
        What::Skills { skills_from: mark }
    }

    fn has_extension(&mut self, name: &str) -> What {
        let kept = InstalledExtension::without_files(&Package::new("{}", ""));
        self.index.state.extensions.insert(name.into(), kept);
        let extension: ExtensionId = name.parse().unwrap();
        What::Extension { extension }
    }

    fn says(&self) -> Vec<(String, &'static str)> {
        let rows = rows(&self.index, self.own).into_iter();
        rows.map(|row| (row.words, row.button)).collect()
    }
}

fn said(all: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
    let all = all.iter();
    all.map(|(words, button)| ((*words).to_owned(), *button))
        .collect()
}

#[test]
fn an_account_is_one_row_that_only_says_where_if_that_isnt_clear() {
    let mut home = Home::new(&["atlas"]);
    home.wants(home.signs_in_on(0..1));
    assert_eq!(home.says(), said(&[("Claude is signed out", "Sign in")]));
    let mut home = Home::new(&["atlas", "forge", "truckee"]);
    home.wants(home.signs_in_on(0..1));
    let on_atlas = said(&[("Claude is signed out on atlas", "Sign in")]);
    assert_eq!(home.says(), on_atlas);
    let mut inside = Home::new(&["atlas", "forge"]);
    inside.wants(inside.signs_in_on(0..1));
    inside.index.state.habitat = HabitatKind::Sandbox;
    let atlas = inside.devices[0];
    let info = inside.index.workers.get_mut(&atlas).unwrap();
    info.habitats.sandboxes = Some(SandboxAvailability::Ready);
    info.agents.profiles = inside.index.state.profiles.keys().copied().collect();
    let words = "Claude isn't signed in for sandboxes on atlas";
    assert_eq!(inside.says(), said(&[(words, "Sign in")]));
    home.wants(home.signs_in_on(1..3));
    let on_all = said(&[("Claude is signed out on 3 devices", "Sign in")]);
    assert_eq!(home.says(), on_all);
    for its in &mut home.index.todos[1..] {
        its.is_put_off = true;
    }
    assert_eq!(home.says(), on_atlas);
}

#[test]
fn an_agent_that_isnt_there_yet_didnt_install() {
    let mut home = Home::new(&["atlas", "forge"]);
    let agent = Harness::Codex;
    let [atlas, forge] = home.devices[..] else {
        panic!("two devices");
    };
    home.wants([atlas, forge].map(|failed_on| What::FailedAgent { failed_on, agent }));
    for (at, is_there) in [(atlas, true), (forge, false)] {
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        let its = &mut info.agents;
        its.installing = Some(vec![agent.name().to_owned()]);
        its.installed = vec![agent.name().to_owned(); usize::from(is_there)];
        home.index.workers.insert(at, info);
    }
    home.index.todos[1].isnt_installed = true;
    let not_installed = "forge didn't install Codex";
    let updates = ("atlas didn't update Codex", "Review");
    let both = said(&[updates, (not_installed, "Try again")]);
    assert_eq!(home.says(), both);
    home.index.workers.get_mut(&forge).unwrap().online = false;
    assert_eq!(home.says(), said(&[updates, (not_installed, "Review")]));
}

#[test]
fn twenty_things_are_a_row_for_each_kind_with_the_most_urgent_first() {
    let mut home = Home::new(&["atlas", "forge", "truckee", "studio"]);
    let linear = home.has_linear();
    let phones = ["own:android", "own:ios", "own:web"].map(|name| home.has_extension(name));
    let changed = ["triage", "plan"];
    let skills = home.has_skills(
        SkillOrigin::Connector(linear),
        "Linear",
        Review::HasChanged,
        &changed,
    );
    home.wants([skills]);
    home.wants(phones);
    home.wants(home.all_about(TrustAlert::Outdated));
    home.wants([What::FailedUpdate {
        failed_update: home.devices[2],
    }]);
    let agent = Harness::ClaudeCode;
    home.wants([home.devices[2]].map(|failed_on| What::FailedAgent { failed_on, agent }));
    let agent = Harness::Codex;
    home.wants(
        [home.devices[0], home.devices[1]].map(|failed_on| What::FailedAgent { failed_on, agent }),
    );
    home.wants([What::SignIn(SignInTo::Connector { connector: linear })]);
    home.wants(home.signs_in_on(0..4));
    home.wants(home.all_about(TrustAlert::Joined));
    home.wants([home.all_about(TrustAlert::CopiedKey)[1]]);
    home.can_all_update();
    let expected = said(&[
        ("forge's key is in two places", "Review"),
        ("4 devices joined", "Review"),
        ("Claude is signed out on 4 devices", "Sign in"),
        ("Linear needs a sign-in", "Sign in"),
        ("truckee didn't update", "Try again"),
        ("truckee didn't update Claude Code", "Review"),
        ("2 devices didn't update Codex", "Review"),
        ("4 devices need an update", "Update all"),
        ("3 extensions aren't set up", "Review"),
        ("2 skills from Linear have new versions", "Review"),
    ]);
    assert_eq!(home.says(), expected);
    home.index.updates = None;
    let when_none_can = home.says().into_iter();
    let update: Vec<_> = when_none_can
        .filter(|(words, _)| words.contains("update"))
        .map(|(_, button)| button)
        .collect();
    assert_eq!(update, ["Review"; 4]);
    let rows = rows(&home.index, home.own);
    let stay: Vec<_> = rows.iter().filter(|row| !row.can_wait()).collect();
    assert_eq!(stay.len(), 1, "only a copied key can't be put off");
    assert_eq!(stay[0].words, "forge's key is in two places");
}

#[test]
fn each_source_of_skills_is_a_row_that_says_what_it_needs() {
    let mut home = Home::new(&["atlas"]);
    let linear = home.has_linear();
    let wanted = || Review::Wanted { since_ms: 7 };
    let repository = "dana/skills".to_owned();
    let state = &mut home.index.state;
    state.skills.insert(repository.clone(), Skills::default());
    let repository = SkillOrigin::Repository(repository);
    let whats = [
        home.has_skills(
            SkillOrigin::Connector(linear),
            "Linear",
            wanted(),
            &["triage", "plan"],
        ),
        home.has_skills(repository, "Dana/skills", wanted(), &["changelog"]),
    ];
    home.wants(whats);
    let mut says = home.says();
    says.sort();
    let one_each = said(&[
        ("Agents want 2 skills from Linear", "Review"),
        ("An agent wants changelog from Dana/skills", "Review"),
    ]);
    assert_eq!(says, one_each);
    home.index.skill_sources.clear();
    assert!(home.says().is_empty(), "it's settled");
}

#[test]
fn the_bell_has_news_until_it_was_opened_and_not_of_what_was_put_off() {
    let mut home = Home::new(&["atlas"]);
    let own = home.own;
    assert_eq!(news(&home.index, own), None);
    home.wants(home.signs_in_on(0..1));
    assert_eq!(news(&home.index, own), Some(State::NeedsYou));
    home.index.notifications.seen_ms = 5;
    assert_eq!(news(&home.index, own), None);
    home.index.notifications.seen_ms = 4;
    home.index.todos[0].is_put_off = true;
    assert_eq!(news(&home.index, own), None);
}

#[test]
fn an_app_in_doubt_isnt_told_of_devices_except_that_its_own_key_was_copied() {
    let mut home = Home::new(&["atlas"]);
    let device = home.own;
    let its_own = |about| What::Device { device, about };
    home.wants(home.all_about(TrustAlert::Joined));
    assert_eq!(home.says(), said(&[("atlas joined", "Review")]));
    home.wants([its_own(TrustAlert::Joined)]);
    home.is_asked_about_itself(TrustAlert::Joined);
    assert_eq!(home.says(), [], "it may not answer for the others");
    home.wants([its_own(TrustAlert::CopiedKey)]);
    home.is_asked_about_itself(TrustAlert::CopiedKey);
    let own = said(&[("This app's key is in two places", "Review")]);
    assert_eq!(home.says(), own);
}

#[test]
fn a_key_that_stopped_working_is_one_thing_to_do_whichever_agents_use_it() {
    let mut home = Home::new(&["Truckee"]);
    let key = KeyId::made_at(1);
    let [one, two] = [2, 3].map(ProfileId::made_at);
    let with = |harness| Profile {
        name: "OpenRouter".into(),
        harness,
        account: Account::at_provider("openrouter", key, "sk-or-4f2a"),
        group: None,
    };
    let its = vec![
        (one, with(Harness::ClaudeCode)),
        (two, with(Harness::Codex)),
    ];
    home.index.state.add_key(key, its).unwrap();
    let sign_in = |profile| What::SignIn(SignInTo::Profile { profile, on: None });
    home.wants([one, two].map(sign_in));
    let all = rows(&home.index, home.own);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].words, "OpenRouter's key stopped working");
    assert_eq!(all[0].whats.len(), 2, "putting it off puts off both");
    assert!(matches!(all[0].logo, Logo::Extension(_)));
}

#[test]
fn each_copied_key_is_a_row_since_each_gets_its_own_answer() {
    let mut home = Home::new(&["atlas", "forge"]);
    home.wants(home.all_about(TrustAlert::CopiedKey));
    let both = said(&[
        ("atlas's key is in two places", "Review"),
        ("forge's key is in two places", "Review"),
    ]);
    assert_eq!(home.says(), both);
    let rows = rows(&home.index, home.own);
    let about: Vec<_> = rows.iter().filter_map(Row::copied_key).collect();
    assert_eq!(about, home.devices);
}
