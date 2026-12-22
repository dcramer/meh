use super::*;
use meh_link::{
    api::{KnownSkill, KnownSkills, connectors::ConnectorState},
    shared::{Connector, McpServer, Project, Skills, UsedIn},
};
use meh_proto::id::{ConnectorId, ThreadId};

const REFUNDS: &str = "skill://acme/billing/refunds/SKILL.md";
const ELSEWHERE: &str = "skill://elsewhere/SKILL.md";

struct Home {
    index: Index,
    project: ProjectId,
}

fn only_for(group: Option<&str>) -> Option<String> {
    group.map(str::to_owned)
}

impl Home {
    fn new() -> Self {
        let (mut index, project) = (Index::default(), ProjectId::made_at(1));
        let its = Project {
            group: only_for(Some("Work")),
            ..Project::default()
        };
        index.state.projects.insert(project, its);
        Self { index, project }
    }

    fn has_repository(&mut self, repository: &str, group: Option<&str>, names: &[&str]) {
        let skills = Skills {
            group: only_for(group),
            ..Skills::default()
        };
        self.index.state.skills.insert(repository.into(), skills);
        let skill = |name: &&str| KnownSkill {
            name: (*name).to_owned(),
            ..KnownSkill::default()
        };
        let known = KnownSkills {
            skills: names.iter().map(skill).collect(),
            ..KnownSkills::default()
        };
        self.index.skills.insert(repository.into(), known);
    }

    fn has_connector(
        &mut self,
        name: &str,
        server: McpServer,
        skills: &[(&str, Standing)],
    ) -> Whose {
        let id = ConnectorId::made_at(self.index.state.connectors.len() as u64 + 1);
        let connector = Connector {
            name: name.to_owned(),
            server,
            used_in: UsedIn::default(),
        };
        self.index.state.connectors.insert(id, connector);
        self.index.state.settle(1);
        let skill = |(uri, standing): &(&str, Standing)| ConnectorSkill {
            uri: (*uri).to_owned(),
            name: last_part(uri).to_owned(),
            about: String::new(),
            standing: *standing,
            sum: None,
        };
        let state = ConnectorState {
            skills: skills.iter().map(skill).collect(),
            ..ConnectorState::default()
        };
        self.index.connectors.insert(id, state);
        id.into()
    }

    fn has_service(&mut self, name: &str, skills: &[(&str, Standing)]) -> Whose {
        let server = McpServer::Http {
            url: format!("https://{}.example.com/mcp", pack_name(name)),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        self.has_connector(name, server, skills)
    }

    fn finds(&self, skill: &str) -> Found {
        self.finds_after_a_look(skill, false)
    }

    fn finds_after_a_look(&self, skill: &str, was_found: bool) -> Found {
        let asked = WantSkill {
            thread: ThreadId::made_at(1),
            skill: skill.to_owned(),
            was_found,
        };
        There::of(&self.index, self.project).finds(&asked)
    }

    fn wants(&self, skill: &str) -> Option<(String, SkillsFrom, String)> {
        match self.finds(skill) {
            Found::Wanted(its) => Some((its.name, its.from, its.which)),
            _ => None,
        }
    }
}

fn of(repository: &str, name: &str, skill: &str) -> Option<(String, SkillsFrom, String)> {
    let from = SkillsFrom::Repository(repository.to_owned());
    Some((name.to_owned(), from, skill.to_owned()))
}

fn names(all: &[&str]) -> Found {
    let names = all.iter().map(|name| (*name).to_owned()).collect();
    Found::Is(SkillIs::OneOf { names })
}

const NOT_THERE: Found = Found::Is(SkillIs::NotThere);

#[test]
fn only_a_whole_name_of_what_the_project_may_use_asks_the_person() {
    let mut home = Home::new();
    home.has_repository("dana/skills", Some("Work"), &["changelog", "ship"]);
    home.has_repository("sam/private", Some("Home"), &["diary"]);
    let changelog = of("dana/skills", "dana-skills:changelog", "changelog");
    assert_eq!(home.wants("dana-skills:changelog"), changelog);
    assert_eq!(home.wants("Dana/skills:changelog"), changelog);
    assert_eq!(home.finds("changelog"), names(&["dana-skills:changelog"]));
    for other in [
        "sam-private:diary",
        "sam/private:diary",
        "diary",
        "dana-skills:nope",
        "else/skills:changelog",
        "",
        ":",
    ] {
        assert_eq!(home.finds(other), NOT_THERE, "{other}");
    }
    let its = home.index.state.skills.get_mut("dana/skills").unwrap();
    its.picked = meh_proto::skills::Picked::All;
    assert_eq!(home.finds("dana-skills:changelog"), Found::Is(SkillIs::On));
    assert_eq!(home.finds("changelog"), NOT_THERE, "none of them is off");
}

#[test]
fn two_repositories_with_one_short_name_are_told_apart() {
    let mut home = Home::new();
    home.has_repository("acme/big-skills", None, &["ship"]);
    home.has_repository("acme-big/skills", None, &["ship", "test"]);
    let both = names(&["acme-big/skills:ship", "acme/big-skills:ship"]);
    assert_eq!(home.finds("acme-big-skills:ship"), both);
    let ship = of("acme/big-skills", "acme/big-skills:ship", "ship");
    assert_eq!(home.wants("acme/big-skills:ship"), ship);
    let test = of("acme-big/skills", "acme-big/skills:test", "test");
    assert_eq!(home.wants("acme-big-skills:test"), test);
}

#[test]
fn a_connectors_skill_says_how_it_stands() {
    let mut home = Home::new();
    let whose = home.has_service(
        "Acme",
        &[
            (REFUNDS, Standing::Off),
            ("skill://sorted/SKILL.md", Standing::On),
            ("skill://moved/SKILL.md", Standing::Changed { since_ms: 1 }),
            ("skill://live/SKILL.md", Standing::CantBeUsed),
        ],
    );
    let from = SkillsFrom::Connector(whose);
    let refunds = Some(("acme:refunds".to_owned(), from, REFUNDS.to_owned()));
    for asked in ["acme:refunds", "acme-mcp:refunds", REFUNDS] {
        assert_eq!(home.wants(asked), refunds, "{asked}");
    }
    assert_eq!(home.wants(&format!("acme:{REFUNDS}")), refunds);
    assert_eq!(home.finds("acme:sorted"), Found::Is(SkillIs::On));
    let name = "acme:moved".to_owned();
    assert_eq!(
        home.finds("acme:moved"),
        Found::Is(SkillIs::Changed { name })
    );
    let name = "acme:live".to_owned();
    assert_eq!(
        home.finds("acme:live"),
        Found::Is(SkillIs::CantBeUsed { name })
    );
}

#[test]
fn an_address_goes_only_to_the_connector_its_from() {
    let mut home = Home::new();
    let acme = home.has_service("Acme", &[(REFUNDS, Standing::Off)]);
    let uri = ELSEWHERE.to_owned();
    let look = Found::LookUp { whose: acme, uri };
    assert_eq!(home.finds(ELSEWHERE), look, "no other has skills");
    home.has_service("Empty", &[]);
    assert_eq!(home.finds(ELSEWHERE), look);
    home.has_service("Tracker", &[(ELSEWHERE, Standing::Off)]);
    assert!(
        home.wants(ELSEWHERE).is_some(),
        "only one is known to have it"
    );
    assert_eq!(home.finds(&format!("acme:{ELSEWHERE}")), look);
    let sources = ["acme", "tracker"].map(str::to_owned).into();
    let either = Found::Is(SkillIs::WithoutItsSource { sources });
    assert_eq!(home.finds("skill://nowhere/SKILL.md"), either);
    let long = format!("acme:skill://{}/SKILL.md", "a".repeat(LONGEST_ADDRESS));
    for other in [
        "nobody:skill://elsewhere/SKILL.md",
        "acme:skill://elsewhere/readme.md",
        "acme:skill://else where/SKILL.md",
        &long,
    ] {
        assert_eq!(home.finds(other), NOT_THERE, "{other}");
    }
}

#[test]
fn a_program_on_a_device_is_asked_there_first() {
    let mut home = Home::new();
    let server = McpServer::Command {
        command: "notes".into(),
        args: vec![],
        secrets: vec![],
    };
    let whose = home.has_connector("Notes", server, &[]);
    let asked = format!("notes:{ELSEWHERE}");
    let Found::Is(SkillIs::LookThere { connector, uri, .. }) = home.finds(&asked) else {
        panic!("the device has to look");
    };
    assert_eq!((&*connector, &*uri), ("Notes", ELSEWHERE));
    let Found::Wanted(its) = home.finds_after_a_look(&asked, true) else {
        panic!("the device found it");
    };
    let from = SkillsFrom::Connector(whose);
    assert_eq!((&*its.name, its.from), ("notes:elsewhere", from));
}
