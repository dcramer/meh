use super::{
    super::discovery::{Left, offers},
    *,
};
use meh_link::api::{FoundRepository, GitHubRepository, projects::ProjectOffer};

fn folder(name: &str, remote: Option<&str>, touched_ms: u64) -> FoundRepository {
    FoundRepository {
        path: format!("/home/dana/src/{name}"),
        shown: format!("~/src/{name}"),
        name: name.into(),
        remote: remote.map(str::to_owned),
        touched_ms,
        used_for: None,
    }
}

fn on_github(name: &str, pushed_ms: u64) -> GitHubRepository {
    GitHubRepository {
        name: format!("acme/{name}"),
        remote: format!("https://github.com/acme/{name}.git"),
        pushed_ms,
    }
}

fn left(settings: &Settings, there: &[FoundRepository], on_github: &[GitHubRepository]) -> Left {
    offers(settings, there, on_github, &|name: &str| match name {
        "acme/old" => "acme/new".to_owned(),
        _ => name.to_owned(),
    })
}

fn names(left: &Left) -> Vec<&str> {
    left.offers
        .iter()
        .map(|offer| offer.name.as_str())
        .collect()
}

fn with(id: ProjectId, project: Project) -> Settings {
    let mut settings = Settings::default();
    settings.projects.insert(id, project);
    settings
}

#[test]
fn a_repository_there_and_on_github_is_offered_once_and_the_latest_comes_first() {
    let there = [
        folder("api", Some("git@github.com:acme/api"), 30),
        folder("docs", Some("git@github.com:acme/docs"), 10),
        folder("scratch", None, 0),
    ];
    let github = [("client", 40), ("api", 35), ("web", 20), ("done", 5)];
    let github = github.map(|(name, at)| on_github(name, at));
    let done = at(Some("git@github.com:Acme/done.git"), None);
    let left = left(&with(ProjectId::made_at(1), done), &there, &github);
    let wanted = ["acme/client", "api", "acme/web", "docs", "scratch"];
    assert_eq!(names(&left), wanted);
    assert!(left.some_are_projects);
    let api = ProjectOffer {
        name: "api".into(),
        remote: Some("git@github.com:acme/api".into()),
        path: Some("/home/dana/src/api".into()),
        shown: Some("~/src/api".into()),
        last_used_ms: Some(30),
    };
    assert_eq!(left.offers[1], api);
    assert_eq!(left.offers[4].last_used_ms, None);
}

#[test]
fn what_is_a_project_already_is_left_out() {
    let id = ProjectId::made_at(1);
    let none = Settings::default();
    let api = [folder("api", Some("git@github.com:acme/api"), 1)];
    let new = [folder("renamed", Some("git@github.com:acme/new"), 1)];
    let made = [FoundRepository {
        used_for: Some(id),
        ..folder("my-app", None, 1)
    }];
    let same_name = [folder("api", None, 1)];
    let without = with(id, at(None, None));
    for (settings, there) in [
        (with(id, at(Some(API), None)), &api),
        (
            with(id, at(Some("https://github.com/acme/old"), None)),
            &new,
        ),
        (without.clone(), &made),
        (without.clone(), &same_name),
    ] {
        let left = left(&settings, there, &[]);
        assert_eq!((names(&left), left.some_are_projects), (vec![], true));
        let left = self::left(&none, there, &[]);
        assert_eq!((left.offers.len(), left.some_are_projects), (1, false));
    }
    let left = left(&without, &api, &[]);
    assert_eq!(names(&left), ["api"], "its name isn't enough");
}

#[test]
fn of_two_clones_the_one_used_last_is_offered() {
    let there = [
        folder("api-old", Some("https://github.com/acme/api.git"), 10),
        folder("api", Some("git@github.com:acme/api"), 20),
        folder("one", None, 0),
        folder("two", None, 0),
    ];
    let left = left(&Settings::default(), &there, &[on_github("api", 30)]);
    assert_eq!(names(&left), ["api", "one", "two"]);
}
