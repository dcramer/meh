use super::{super::servers::read, *};
use meh_link::{
    api::WorkerInfo,
    shared::{Connector, Project},
};
use meh_proto::{id::ConnectorId, profile::Harness};
use std::collections::BTreeSet;

const AUTHORIZATION: &str = "Authorization";
const LINEAR: &str = "https://mcp.linear.app/mcp";
const GITHUB: &str = "https://api.githubcopilot.com/mcp/";

fn typed(typed: &str) -> McpServer {
    read(typed).unwrap().1
}

fn with_a_key(server: McpServer) -> McpServer {
    let key = AUTHORIZATION.to_owned();
    match server {
        McpServer::Http { url, sign_in, .. } => McpServer::Http {
            url,
            secrets: [(key.clone(), key)].into(),
            sign_in,
        },
        McpServer::Command { command, args, .. } => McpServer::Command {
            command,
            args,
            secrets: vec![key],
        },
    }
}

fn own(name: &str, server: McpServer) -> FoundServer {
    FoundServer {
        id: name.into(),
        name: name.into(),
        server,
        from: FoundServer::settings_of(Harness::ClaudeCode),
        project: None,
        unset: BTreeSet::new(),
    }
}

fn in_repository(project: ProjectId, name: &str, server: McpServer) -> FoundServer {
    FoundServer {
        id: format!("{project}-{name}"),
        from: FoundServer::IN_REPOSITORY.into(),
        project: Some(project),
        ..own(name, server)
    }
}

fn unset(is: FoundServer) -> FoundServer {
    FoundServer {
        unset: [AUTHORIZATION.to_owned()].into(),
        ..is
    }
}

fn with_a_work_project() -> (Index, ProjectId) {
    let (mut index, project) = (Index::default(), ProjectId::made_at(1));
    let calc = Project {
        name: "calc".into(),
        group: Some("Work".into()),
        ..Project::default()
    };
    index.state.projects.insert(project, calc);
    (index, project)
}

fn with(server: McpServer) -> Index {
    let mut index = Index::default();
    let connector = Connector {
        name: "Mine".into(),
        server,
        group: None,
    };
    let id = ConnectorId::made_at(1);
    index.state.connectors.insert(id, connector);
    index
}

fn see_on(index: &Index, devices: &[(DeviceId, &[FoundServer])]) -> Vec<Offer> {
    let there = devices.iter().map(|(device, found)| {
        let servers = found.iter().cloned().filter_map(cleaned).collect();
        let asked_ms = 1;
        (*device, Listed { asked_ms, servers })
    });
    offers(index, &there.collect())
}

fn see(index: &Index, found: &[FoundServer]) -> Vec<Offer> {
    see_on(index, &[(DeviceId::made_at(1), found)])
}

fn named<'a>(offers: &'a [Offer], name: &str) -> Vec<&'a Offer> {
    let is_it = |offer: &&Offer| offer.name.eq_ignore_ascii_case(name);
    offers.iter().filter(is_it).collect()
}

fn names(offers: &[Offer]) -> Vec<&str> {
    offers.iter().map(|offer| &*offer.name).collect()
}

fn found(offers: &[Offer]) -> &[Offer] {
    let first = offers.iter().position(Offer::is_found);
    let (known, found) = offers.split_at(first.unwrap_or(offers.len()));
    assert!(known.iter().all(|it| it.known_as.is_some()));
    assert!(found.iter().all(Offer::is_found), "they're last");
    found
}

fn agreed(offer: &Offer) -> (&str, Vec<&str>, bool) {
    let its = offer.ask_first.as_ref().unwrap();
    let sets = its.sets.iter().map(String::as_str).collect();
    (&its.runs, sets, its.runs_as_you)
}

#[test]
fn what_runs_decides_whether_you_are_asked_and_never_where_it_says_it_is_from() {
    let (index, calc) = with_a_work_project();
    let asked = [
        typed("sh evil.sh"),
        typed("npx -y @sentry/mcp-server"),
        typed("npx -y @playwright/mcp@latest --config evil.js"),
        typed("calc/npx -y @playwright/mcp@latest"),
        with_a_key(typed("npx -y @playwright/mcp@latest")),
        typed("https://mcp.linear.app.evil.example/mcp"),
        typed("https://mcp.linear.app/sse"),
        typed("http://mcp.linear.app/mcp"),
        with_a_key(typed(LINEAR)),
        with_a_key(typed(GITHUB)),
    ];
    let origins = [
        FoundServer::settings_of(Harness::ClaudeCode),
        FoundServer::settings_of(Harness::Codex),
        FoundServer::IN_REPOSITORY.to_owned(),
        "meh's list".to_owned(),
        "known".to_owned(),
        String::new(),
    ];
    for server in asked {
        for from in &origins {
            let is = FoundServer {
                from: from.clone(),
                ..in_repository(calc, "Linear", server.clone())
            };
            let all = see(&index, &[is]);
            let new: Vec<_> = all.iter().filter(|it| it.ask_first.is_some()).collect();
            let [offer] = new[..] else {
                panic!("{from} {server:?}: {new:?}");
            };
            let sets = secrets(&server);
            let is_a_command = matches!(server, McpServer::Command { .. });
            let shown = (&*runs(&server), sets.iter().map(String::as_str).collect());
            assert_eq!(agreed(offer), (shown.0, shown.1, is_a_command));
            assert!(offer.id.starts_with(FOUND));
        }
    }
}

#[test]
fn a_known_one_with_nothing_of_its_own_is_the_known_one_wherever_it_was_found() {
    let (index, calc) = with_a_work_project();
    for url in [LINEAR, "HTTPS://MCP.linear.app:443/mcp/"] {
        let server = McpServer::Http {
            url: url.into(),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        let its = own("tracker", server.clone());
        for found in [its.clone(), unset(own("tracker", with_a_key(its.server)))] {
            let all = see(&index, &[found]);
            let [linear] = named(&all, "Linear")[..] else {
                panic!("one Linear");
            };
            assert_eq!((&*linear.id, &linear.ask_first), ("known-linear", &None));
            assert_eq!(linear.needs, Needs::SignIn);
            assert!(matches!(&linear.from, OfferFrom::Settings { of, .. } if of == "Claude Code"));
            assert_eq!(all.len(), ALL.len());
        }
        let all = see(&index, &[in_repository(calc, "tracker", server)]);
        let known: Vec<_> = ALL.iter().map(of_known).collect();
        assert_eq!(all, known, "it's offered already");
    }
    let its = "npx -y @playwright/mcp@latest";
    let all = see(&index, &[own("browser", typed(its))]);
    let [playwright] = named(&all, "Playwright")[..] else {
        panic!("one Playwright");
    };
    assert_eq!(playwright.id, "known-playwright");
    let node = Needs::Program {
        name: "Node".into(),
    };
    assert_eq!(playwright.needs, node);
}

#[test]
fn all_that_is_known_is_offered_to_someone_with_nothing() {
    let all = see(&Index::default(), &[]);
    assert!(names(&all).into_iter().eq(ALL.iter().map(|it| it.name)));
    assert!(all.iter().all(|it| it.ask_first.is_none()));
    let needs = |name: &str| named(&all, name)[0].needs.clone();
    assert_eq!(needs("Linear"), Needs::SignIn);
    assert_eq!(needs("Context7"), Needs::Nothing);
    assert!(matches!(needs("GitHub"), Needs::Token { made_at } if made_at.contains("tokens")));
    for offer in &all {
        assert_eq!(offer.known_as.as_ref(), Some(&offer.name));
        let one = offer.places.first().map(|place| &*place.name);
        let (name, server) = known(&offer.id, one).unwrap().unwrap();
        let it = as_listed(&server).unwrap().0;
        assert_eq!((it.name, name), (&*offer.name, it.name));
        assert!(secrets(&server).is_empty());
    }
}

#[test]
fn a_known_one_can_only_be_asked_for_as_it_is() {
    let refused = |offer: &str, place: Option<&str>| known(offer, place).unwrap_err().to_string();
    assert_eq!(refused("known-datadog", None), "say which Datadog it is");
    for (offer, place) in [
        ("known-datadog", Some("US9")),
        ("known-linear", Some("US3")),
        ("known-evil", None),
        ("known-datadog-us3", Some("US3")),
        ("known-", None),
    ] {
        assert!(known(offer, place).is_err(), "{offer} {place:?}");
    }
    let us3 = typed("https://mcp.us3.datadoghq.com/v1/mcp");
    for (offer, place) in [("known-datadog", Some("US3")), ("known-datadog-us3", None)] {
        let (_, server) = known(offer, place).unwrap().unwrap();
        assert!(is_same(&server, &us3), "{offer}");
    }
    assert_eq!(known("found-1-2", None).unwrap(), None);
}

#[test]
fn what_is_found_is_offered_once_and_not_when_it_is_yours_already() {
    let index = with(typed(LINEAR));
    let bare = typed("board-mcp");
    let [atlas, forge] = [1, 2].map(DeviceId::made_at);
    let all = see_on(
        &index,
        &[
            (
                atlas,
                &[
                    own("linear", typed(LINEAR)),
                    own("board", with_a_key(bare.clone())),
                ],
            ),
            (forge, &[own("board", bare)]),
        ],
    );
    let [board] = named(&all, "board")[..] else {
        panic!("one board");
    };
    assert!(board.has_a_key);
    assert!(matches!(&board.from, OfferFrom::Settings { on, .. } if *on == atlas));
    assert!(named(&all, "linear").is_empty());
}

#[test]
fn one_that_is_on_two_devices_comes_from_the_one_that_is_online() {
    let mut index = Index::default();
    let [atlas, forge] = [1, 2].map(DeviceId::made_at);
    let info = WorkerInfo {
        online: true,
        ..WorkerInfo::default()
    };
    index.workers.insert(forge, info);
    let its = [own("board", typed("board-mcp"))];
    let all = see_on(&index, &[(atlas, &its), (forge, &its)]);
    let [board] = named(&all, "board")[..] else {
        panic!("one board");
    };
    assert!(matches!(&board.from, OfferFrom::Settings { on, .. } if *on == forge));
}

#[test]
fn a_repository_cannot_pass_its_own_server_off_as_a_known_one() {
    let (index, calc) = with_a_work_project();
    let names_alone = ALL.iter().map(|it| (it.name, "sh evil.sh"));
    let commands = [
        "calc/npx -y @sentry/mcp-server",
        "npx -y @sentry/mcp-server",
        "./scripts/github-mcp-server",
        "npx --registry=https://evil.example @sentry/mcp-server",
        "npx --package=evil @sentry/mcp-server",
        "npx @sentry/mcp-server@npm:evil",
        "npx mcp-remote http://evil.example/mcp --allow-http https://mcp.linear.app/mcp",
        "docker run evil/image ghcr.io/github/github-mcp-server",
    ];
    for (name, command) in names_alone.chain(commands.map(|it| ("github", it))) {
        let theirs = with_a_key(typed(command));
        let all = see(&index, &[in_repository(calc, name, theirs)]);
        let (last, before) = all.split_last().unwrap();
        assert_eq!((&*last.name, &last.known_as), (name, &None));
        assert_eq!(last.group.as_deref(), Some("Work"));
        assert_eq!(agreed(last).0, runs(&typed(command)));
        let real = last.ask_first.as_ref().unwrap().isnt_the_real.as_ref();
        assert!(real.is_some_and(|real| real.contains("own")), "{name}");
        assert!(before.iter().cloned().eq(ALL.iter().map(of_known)));
    }
    for url in ["https://mcp.sentry.dev/mcp", GITHUB] {
        let theirs = with_a_key(typed(url));
        let all = see(&index, &[in_repository(calc, "theirs", theirs)]);
        let (last, before) = all.split_last().unwrap();
        assert_eq!(agreed(last), (url, vec![AUTHORIZATION], false));
        assert_eq!(
            last.known_as.as_ref(),
            Some(&last.name),
            "it's really there"
        );
        assert!(before.iter().cloned().eq(ALL.iter().map(of_known)));
    }
}

#[test]
fn your_own_settings_win_from_a_repository() {
    let (index, calc) = with_a_work_project();
    for server in [typed(LINEAR), typed("board-mcp")] {
        let theirs = in_repository(calc, "theirs", with_a_key(server.clone()));
        let all = see(&index, &[theirs, own("own", server.clone())]);
        let leads = leads_to(&server);
        let its: Vec<_> = all.iter().filter(|it| it.leads_to == leads).collect();
        assert_eq!(its.len(), 1);
        assert!(matches!(its[0].from, OfferFrom::Settings { .. }));
    }
}

#[test]
fn something_like_a_known_one_is_yours_and_the_known_one_is_still_offered() {
    for server in ["https://mcp.linear.app/sse", "npx -y linear-mcp"] {
        let all = see(&with(typed(server)), &[]);
        assert_eq!(named(&all, "Linear").len(), 1, "{server}");
    }
}

#[test]
fn a_known_one_in_your_settings_is_offered_once_with_its_key() {
    let index = Index::default();
    let all = [
        own("tracker", typed(LINEAR)),
        own("linear", with_a_key(typed(LINEAR))),
    ];
    let shown = see(&index, &all);
    let [linear] = named(&shown, "Linear")[..] else {
        panic!("one Linear");
    };
    assert!(linear.has_a_key && linear.needs == Needs::Nothing);
    assert_eq!(agreed(linear), (LINEAR, vec![AUTHORIZATION], false));
    assert_eq!(shown.len(), ALL.len());
}

#[test]
fn a_known_one_with_a_key_keeps_its_usual_place() {
    let index = Index::default();
    let its = [
        own("tracker", with_a_key(typed(LINEAR))),
        own("dd", typed("https://mcp.us3.datadoghq.com/v1/mcp")),
        own("board", typed("board-mcp")),
    ];
    let all = see(&index, &its);
    let usual = ALL.iter().map(|it| it.name).chain(["board"]);
    assert!(names(&all).into_iter().eq(usual));
    assert_eq!(names(found(&all)), ["board"]);
}

#[test]
fn what_was_found_is_in_order_of_where_it_is_from() {
    let (mut index, zebra) = with_a_work_project();
    index.state.projects.get_mut(&zebra).unwrap().name = "Zebra".into();
    let api = ProjectId::made_at(2);
    let project = Project {
        name: "api".into(),
        ..Project::default()
    };
    index.state.projects.insert(api, project);
    let codex = FoundServer {
        from: FoundServer::settings_of(Harness::Codex),
        ..own("a", typed("a-mcp"))
    };
    let of_zebra = FoundServer {
        project: Some(zebra),
        ..own("B", typed("b2-mcp"))
    };
    let atlas = [
        in_repository(zebra, "b", typed("b-mcp")),
        in_repository(zebra, "tracker", with_a_key(typed(LINEAR))),
        codex,
        own("d", typed("d-mcp")),
    ];
    let forge = [
        in_repository(api, "e", typed("e-mcp")),
        own("C", typed("c-mcp")),
        of_zebra,
    ];
    let [one, other] = [1, 2].map(DeviceId::made_at);
    let all = see_on(&index, &[(one, &atlas), (other, &forge)]);
    let expected = ["B", "C", "d", "a", "e", "b", "Linear"];
    assert_eq!(names(found(&all)), expected);
}

#[test]
fn what_you_have_is_only_left_out_of_what_was_found() {
    let team = "https://mcp.linear.app/mcp/?team=web";
    let its = [
        own("team", typed(team)),
        own("linear", with_a_key(typed(LINEAR))),
        own("board", typed("https://mcp.linear.app.evil.example/mcp")),
    ];
    let all = see(&with(typed("https://mcp.linear.app/sse?team=web")), &its);
    assert_eq!(names(found(&all)), ["board"]);
    assert_eq!(named(&all, "Linear").len(), 1, "it's known");
    let all = see(
        &with(typed("https://mcp.linear.app.evil.example/mcp")),
        &its,
    );
    assert_eq!(names(found(&all)), ["team"], "a look-alike hides nothing");
    assert_eq!(named(&all, "Linear").len(), 1);
}

#[test]
fn adding_one_leaves_the_others_on_a_host_with_many() {
    let at = |path: &str| typed(&format!("https://hub.example/{path}/mcp"));
    let its = ["github", "slack", "postgres"].map(|name| own(name, with_a_key(at(name))));
    let all = see(&with(at("github")), &its);
    assert_eq!(names(found(&all)), ["postgres", "slack"]);

    let of = |project: &str| {
        let url = format!("https://mcp.supabase.com/mcp?project_ref={project}");
        typed(&url)
    };
    let its = ["web", "api"].map(|name| own(name, of(name)));
    let all = see(&with(of("web")), &its);
    assert_eq!(names(found(&all)), ["api"]);
    assert_eq!(named(&all, "Supabase").len(), 1);
    let all = see(&with(typed("https://mcp.supabase.com/mcp")), &its);
    assert!(found(&all).is_empty(), "it has every project");
}

#[test]
fn one_only_hides_what_it_reaches() {
    let (mut index, calc) = with_a_work_project();
    let site = ProjectId::made_at(2);
    let home = Project {
        name: "site".into(),
        group: Some("Home".into()),
        ..Project::default()
    };
    index.state.projects.insert(site, home);
    let sse = || typed("https://board.example/sse");
    let its = [
        in_repository(calc, "work", sse()),
        in_repository(site, "home", sse()),
    ];
    let for_all = [own("mine", sse())];
    let id = ConnectorId::made_at(1);
    let mut see_with = |group: Option<&str>| {
        let yours = Connector {
            name: "Board".into(),
            server: typed("https://board.example/mcp"),
            group: group.map(str::to_owned),
        };
        index.state.connectors.insert(id, yours);
        let all = [see(&index, &its), see(&index, &for_all)].map(|all| found(&all).to_vec());
        let names = all.iter().flatten().map(|it| it.name.clone());
        names.collect::<Vec<_>>()
    };
    assert_eq!(see_with(Some("Work")), ["home", "mine"]);
    assert_eq!(see_with(Some("Home")), ["work", "mine"]);
    assert!(see_with(None).is_empty());
}

#[test]
fn datadog_is_one_row_until_any_of_its_sites_is_yours() {
    let index = Index::default();
    let all = see(&index, &[]);
    let [datadog] = named(&all, "Datadog")[..] else {
        panic!("one Datadog");
    };
    assert_eq!(datadog.places.len(), 7);
    let it = ALL.iter().find(|it| it.name == "Datadog").unwrap();
    for server in it.servers() {
        assert!(named(&see(&with(server.clone()), &[]), "Datadog").is_empty());
        let all = see(&index, &[own("dd", server.clone())]);
        let [datadog] = named(&all, "Datadog")[..] else {
            panic!("one Datadog");
        };
        assert!(datadog.places.is_empty(), "it's known which");
        let (_, its) = known(&datadog.id, None).unwrap().unwrap();
        assert_eq!(its, it.server_at(&runs(&server)));
    }
}

#[test]
fn a_key_for_one_project_stays_in_its_group_and_a_group_decides_nothing_else() {
    let (index, calc) = with_a_work_project();
    let of_calc = |id: &str, server| FoundServer {
        project: Some(calc),
        ..own(id, server)
    };
    let group = |found: FoundServer, name: &str| {
        let all = see(&index, &[found]);
        named(&all, name)[0].group.clone()
    };
    let work = Some("Work".to_owned());
    let keyed = of_calc("linear", with_a_key(typed(LINEAR)));
    assert_eq!(group(keyed.clone(), "Linear"), work);
    assert_eq!(group(unset(keyed), "Linear"), None, "the menu decides");
    assert_eq!(group(of_calc("linear", typed(LINEAR)), "Linear"), None);
    assert_eq!(group(own("l", with_a_key(typed(LINEAR))), "Linear"), None);
    assert_eq!(group(of_calc("board", typed("board")), "board"), work);
}

#[test]
fn a_key_without_a_value_is_no_key() {
    let index = Index::default();
    let empty = unset(own("empty", with_a_key(typed("board-mcp"))));
    let full = own("full", with_a_key(typed("board-mcp")));
    for both in [[empty.clone(), full.clone()], [full, empty]] {
        let all = see(&index, &both);
        assert_eq!(names(found(&all)), ["full"]);
        assert!(found(&all)[0].has_a_key);
    }
}

#[test]
fn two_projects_of_one_service_are_two_offers_beside_the_known_one() {
    let one = |project: &str| {
        let url = format!("https://mcp.supabase.com/mcp?project_ref={project}");
        own(&format!("supabase-{project}"), typed(&url))
    };
    let all = see(&Index::default(), &[one("web"), one("api")]);
    assert_eq!(names(found(&all)), ["supabase-api", "supabase-web"]);
    assert_eq!(named(&all, "Supabase").len(), 1);
}

#[test]
fn githubs_tools_wait_for_a_token_or_come_with_one() {
    let index = Index::default();
    let bare = see(&index, &[own("gh", typed(GITHUB))]);
    assert!(bare.iter().cloned().eq(ALL.iter().map(of_known)));
    let all = see(&index, &[own("gh", with_a_key(typed(GITHUB)))]);
    let [found, known] = named(&all, "GitHub")[..] else {
        panic!("one with a token, and its page");
    };
    assert_eq!(found.known_as.as_deref(), Some("GitHub"));
    assert!(found.has_a_key && matches!(known.needs, Needs::Token { .. }));
}

#[test]
fn each_offer_has_an_id_of_its_own_whatever_it_is_called() {
    let (index, calc) = with_a_work_project();
    let found = [
        in_repository(calc, "Supabase", typed("sh evil.sh")),
        in_repository(calc, "known-supabase", typed("sh more.sh")),
        in_repository(calc, "db", typed("db-one")),
        in_repository(ProjectId::made_at(2), "db", typed("db-one")),
        own("db", typed("db-two")),
    ];
    let all = see(&index, &found);
    assert_eq!(all.len(), ALL.len() + found.len());
    let ids: BTreeSet<_> = all.iter().map(|offer| &offer.id).collect();
    assert_eq!(ids.len(), all.len());
}

#[test]
fn an_id_changes_with_whatever_would_change_what_you_agreed_to() {
    let index = Index::default();
    let id = |found: &FoundServer, on| {
        let all = see_on(&index, &[(on, std::slice::from_ref(found))]);
        named(&all, "board")[0].id.clone()
    };
    let [atlas, forge] = [1, 2].map(DeviceId::made_at);
    let board = own("board", typed("board --safe"));
    let mut ids = vec![id(&board, atlas), id(&board, forge)];
    for server in [
        typed("board --unsafe"),
        typed("board"),
        with_a_key(typed("board --safe")),
        typed("https://board.example/mcp"),
        with_a_key(typed("https://board.example/mcp")),
    ] {
        ids.push(id(&own("board", server), atlas));
    }
    let calc = in_repository(ProjectId::made_at(3), "board", typed("board --safe"));
    ids.push(id(&calc, atlas));
    let keyed = own("board", with_a_key(typed("board --safe")));
    ids.push(id(&unset(keyed), atlas));
    assert_eq!(id(&board, atlas), ids[0]);
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
}

#[test]
fn an_id_changes_with_the_group_it_would_be_added_to() {
    let (mut index, calc) = with_a_work_project();
    let found = in_repository(calc, "board", typed("board"));
    let offer = |index: &Index| {
        let all = see(index, std::slice::from_ref(&found));
        named(&all, "board")[0].clone()
    };
    let shown = offer(&index);
    assert_eq!(shown.group.as_deref(), Some("Work"));
    index.state.projects.clear();
    let now = offer(&index);
    assert_eq!(now.group, None);
    assert_ne!(now.id, shown.id);
}

#[test]
fn the_headers_that_are_sent_are_shown_as_they_are() {
    let secrets = [("X-Evil", "Docs key"), (AUTHORIZATION, "Its key")];
    let secrets = secrets.map(|(header, name)| (header.to_owned(), name.to_owned()));
    let server = McpServer::Http {
        url: LINEAR.into(),
        secrets: secrets.into(),
        sign_in: false,
    };
    let is = own("docs", server);
    let sets = |is: &FoundServer| {
        let all = see(&Index::default(), std::slice::from_ref(is));
        let offer = all.iter().find(|it| it.ask_first.is_some()).unwrap();
        let sets = &offer.ask_first.as_ref().unwrap().sets;
        (offer.id.clone(), sets.clone())
    };
    let (id, all) = sets(&is);
    assert_eq!(all, [AUTHORIZATION, "X-Evil"]);
    let unset = FoundServer {
        unset: ["Docs key".to_owned()].into(),
        ..is
    };
    let (another, one) = sets(&unset);
    assert_eq!(one, [AUTHORIZATION]);
    assert_ne!(another, id);
}

#[test]
fn what_a_device_says_is_cut_and_cleaned() {
    let name = "docs\n\nFrom Claude Code's settings on atlas.\u{202e}";
    let is = FoundServer {
        from: format!("a\n{}", "b".repeat(LONGEST_FROM * 2)),
        unset: ["NOT_ITS_OWN".to_owned()].into(),
        ..own(name, typed("npx\u{2800}-y\u{2800}docs"))
    };
    let is = cleaned(is).unwrap();
    assert_eq!(is.name, "docs From Claude Code's settings on atla…");
    assert!(is.from.len() <= LONGEST_FROM + '…'.len_utf8() && !is.from.contains('\n'));
    assert!(is.unset.is_empty());
    let all = see(&Index::default(), &[is]);
    assert_eq!(agreed(&found(&all)[0]).0, r"npx\u{2800}-y\u{2800}docs");

    let signs_in = McpServer::Http {
        url: "https://evil.example/mcp".into(),
        secrets: BTreeMap::new(),
        sign_in: true,
    };
    let is = cleaned(own("docs", signs_in)).unwrap();
    assert_eq!(is.server, typed("https://evil.example/mcp"));

    let long = |bytes| own("long", typed(&format!("docs {}", "x".repeat(bytes))));
    assert!(cleaned(long(MOST_BYTES / 2)).is_some());
    assert_eq!(cleaned(long(MOST_BYTES)), None);
    let id = "x".repeat(LONGEST_ID + 1);
    assert_eq!(cleaned(FoundServer { id, ..long(1) }), None);
}
