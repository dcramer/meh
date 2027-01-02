use super::*;
use meh_client::{actions::NotDone, client_state::Problem};
use meh_link::api::{
    ErrorCode,
    profiles::StartChatGptSignIn,
    provider_keys::{FinishProviderSignIn, ProviderSignIn, ProviderSignInIs},
};
use meh_proto::profile::Harness;

#[test]
fn an_account_set_up_on_its_device_is_looked_for_there_and_never_opens_the_sheet() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    let device = bench.gateway();
    let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
    bench.actor.board.link = Some(mock.link(bench.actor.runtime.clone()));
    bench.actor.board.index.beneath(|index| {
        let listed = index.threads.get_mut(&thread).expect("it's there");
        listed.worker = device;
        let profile = listed.summary.profile;
        let its = json!({
            "name": "Bedrock", "harness": "claude_code",
            "account": {"type": "on_device", "way": "bedrock"},
        });
        let its = serde_json::from_value(its).expect("a profile");
        index.state.profiles.insert(profile, its);
    });
    says(&mut bench, thread, json!({"call": "signIn"}));
    let done = bench
        .actor
        .runtime
        .block_on(meh_testing::soon(bench.done.recv()))
        .expect("checked");
    bench.actor.finished(done);
    let heard = bench.heard();
    assert!(heard.iter().any(|said| said["heard"] == "toasts"));
    assert!(!heard.iter().any(|said| said["heard"] == "sign_in"));
}

#[test]
fn an_alert_you_tap_while_the_phone_starts_signs_in_once_it_knows_the_account() {
    let mut bench = bench();
    let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
    let link = mock.link(bench.actor.runtime.clone());
    let index = bench.actor.runtime.block_on(link.index());
    let index = index.expect("an index");
    let mut all = meh_client::sign_ins::wanted(&index);
    let to = all.next().unwrap();
    let alert = || Told::News(News::SignInAlert { to });
    let all = || {
        Told::News(News::All {
            index: Box::new(index.clone()),
        })
    };
    bench.actor.told(all());
    bench.actor.told(alert());
    let heard = bench.heard();
    let alert = heard.iter().find(|said| said["heard"] == "sign_in_alert");
    let alert = alert.expect("an alert");
    assert_eq!(alert["title"], "Sign in to Work Claude on studio");

    bench.actor.has_synced = false;
    bench.ask(json!({"ask": "sign_in", "to": alert["to"]}));
    let asks = |bench: &mut Bench| {
        let heard = bench.heard().into_iter();
        heard.filter(|said| said["heard"] == "sign_in").count()
    };
    assert_eq!(asks(&mut bench), 0);
    bench.actor.told(all());
    assert_eq!(asks(&mut bench), 1);
    bench.actor.told(all());
    assert_eq!(asks(&mut bench), 0, "it asks once");
}

#[test]
fn the_sheet_follows_the_one_sign_in_to_an_agent() {
    let mut bench = bench();
    let (profile, device) = (ProfileId::made_at(5), DeviceId::made_at(2));
    let news = |is: AgentSignInIs| {
        Told::News(News::AgentSignIn {
            profile,
            is: Some(Listed {
                run: 7,
                device,
                harness: Harness::IN_MEH[0],
                terminal: None,
                is,
            }),
        })
    };
    let open = |codes_refused| AgentSignInIs::Open {
        url: "https://claude.ai/oauth".into(),
        code: None,
        codes_refused,
    };
    let stages = |bench: &mut Bench| -> Vec<Value> {
        let heard = bench.heard().into_iter();
        heard
            .filter(|said| said["heard"] == "agent_sign_in")
            .collect()
    };
    bench.ask(json!({
        "ask": "start_agent_sign_in", "device": device, "profile": profile,
        "harness": Harness::IN_MEH[0].slug(),
    }));
    assert_eq!(stages(&mut bench)[0]["stage"], "starting");
    bench
        .actor
        .finished(Done::AgentSignInBegan(profile, Some(Ok(Arc::new(7)))));
    bench.actor.told(news(open(0)));
    let said = stages(&mut bench);
    assert_eq!(said[0]["url"], "https://claude.ai/oauth");
    assert_eq!(said[0]["refused"], Value::Null);

    let sends = json!({"ask": "send_agent_sign_in_code", "code": "abc"});
    bench.ask(sends.clone());
    assert_eq!(stages(&mut bench)[0]["stage"], "checking");
    bench.actor.told(news(open(1)));
    let said = stages(&mut bench);
    let refused = "Claude rejected that code. Open the page again to get a new code.";
    assert_eq!(said[0]["refused"], refused);

    bench.actor.told(news(AgentSignInIs::Done { profile }));
    let said = stages(&mut bench);
    assert_eq!(said[0]["stage"], "done");
    assert_eq!(said[0]["profile"], json!(profile));
    bench.ask(sends);
    assert_eq!(stages(&mut bench), [Value::Null; 0], "it's over");
}

#[test]
fn asking_twice_to_sign_in_to_chatgpt_opens_one_page() {
    let mut bench = bench();
    let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
    let link = mock.link(bench.actor.runtime.clone());
    bench.actor.board.connects(link);
    for id in [1, 2] {
        let door = bench
            .actor
            .runtime
            .block_on(OAuthCallbackServer::open())
            .expect("a door");
        bench
            .actor
            .finished(Done::DoorOpened(Some(id), None, Ok(door)));
    }
    let is_going = |bench: &Bench| bench.actor.board.is_doing(|_: &StartChatGptSignIn| true);
    while is_going(&bench) {
        bench.happens();
    }
    let next = || {
        let said = meh_testing::next_from(&bench.heard);
        serde_json::from_str::<Value>(&said).expect("JSON")
    };
    let mut replies = vec![];
    while replies.len() < 2 {
        let said = next();
        if said["heard"] == "reply" {
            replies.push((said["ok"].clone(), said["error"].clone()));
        }
    }
    assert_eq!(replies[0], replies[1], "neither ends the other");
}

#[test]
fn a_page_you_closed_opens_again_and_goes_with_its_gateway() {
    let mut bench = bench();
    let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
    let link = mock.link(bench.actor.runtime.clone());
    let index = bench.actor.runtime.block_on(link.index());
    let index = Box::new(index.expect("an index"));
    let mut all = meh_client::sign_ins::wanted(&index);
    let to = all.find(|to| matches!(to, SignInTo::Connector { .. }));
    let to = crate::sign_ins::id(to.expect("a connector"));
    drop(all);
    bench.actor.board.connects(link.clone());
    bench.actor.told(Told::News(News::All { index }));
    let pages = |bench: &Bench| -> Vec<Value> {
        let heard = bench.heard().into_iter();
        let pages = heard.filter(|said| said["heard"] == "sign_in_page");
        pages.map(|said| said["url"].clone()).collect()
    };
    bench.ask(json!({"ask": "sign_in", "to": to}));
    let first = loop {
        bench.happens();
        if let [page] = &pages(&bench)[..] {
            break page.clone();
        }
    };
    assert!(first.is_string());
    bench.ask(json!({"ask": "sign_in", "to": to}));
    assert_eq!(pages(&bench), [first], "the same page is back");
    bench.actor.board.connects(link);
    bench.actor.settle();
    assert_eq!(pages(&bench), [Value::Null]);
    assert!(bench.actor.sign_ins.in_browser().is_none());
}

#[test]
fn the_sheet_follows_provider_oauth_sign_in() {
    use meh_link::api::provider_keys::ProviderSignInStarted;
    use meh_proto::id::KeyId;

    let mut bench = bench();
    let profile = ProfileId::made_at(12);
    let key = KeyId::made_at(3);
    let stages = |bench: &mut Bench| -> Vec<Value> {
        bench
            .heard()
            .into_iter()
            .filter(|said| said["heard"] == "provider_sign_in")
            .collect()
    };
    bench.ask(json!({
        "ask": "start_provider_sign_in",
        "provider": "opencode-go",
        "profile": profile,
    }));
    let initial = stages(&mut bench);
    assert_eq!(initial[0]["stage"], "starting");

    bench.actor.finished(Done::ProviderSignInBegan(
        1,
        "opencode-go".into(),
        Some(Ok(Arc::new(ProviderSignInStarted {
            run: 42,
            url: "https://opencode.ai/console/device?user_code=ABCD".into(),
            code: "ABCD".into(),
            expires_at_ms: 999_999,
        }))),
    ));
    let waiting = stages(&mut bench);
    assert_eq!(waiting[0]["stage"], "waiting");
    assert_eq!(waiting[0]["code"], "ABCD");

    bench.actor.told(Told::News(News::ProviderSignIn {
        run: 42,
        is: Some(ProviderSignIn {
            run: 42,
            provider: "opencode-go".into(),
            key: None,
            url: "https://opencode.ai/console/device?user_code=ABCD".into(),
            code: "ABCD".into(),
            expires_at_ms: 999_999,
            is: ProviderSignInIs::Done { profile, key },
        }),
    }));
    let done = stages(&mut bench);
    assert_eq!(done[0]["stage"], "done");
    assert_eq!(done[0]["profile"], json!(profile));
}

#[test]
fn a_gateway_restart_fails_an_open_provider_oauth_sign_in() {
    use meh_link::api::provider_keys::ProviderSignInStarted;

    let mut bench = bench();
    let profile = ProfileId::made_at(13);
    let stages = |bench: &mut Bench| -> Vec<Value> {
        bench
            .heard()
            .into_iter()
            .filter(|said| said["heard"] == "provider_sign_in")
            .collect()
    };
    bench.ask(json!({
        "ask": "start_provider_sign_in",
        "provider": "opencode-go",
        "profile": profile,
    }));
    let _ = stages(&mut bench);
    bench.actor.finished(Done::ProviderSignInBegan(
        1,
        "opencode-go".into(),
        Some(Ok(Arc::new(ProviderSignInStarted {
            run: 77,
            url: "https://opencode.ai/console/device?user_code=WXYZ".into(),
            code: "WXYZ".into(),
            expires_at_ms: 999_999,
        }))),
    ));
    let _ = stages(&mut bench);

    bench.actor.sign_ins.is_cut_off();
    bench.actor.told(Told::News(News::All {
        index: Box::new(Index::default()),
    }));
    let failed = stages(&mut bench);
    assert_eq!(failed[0]["stage"], "failed");
    assert_eq!(failed[0]["why"], "This sign-in is no longer active");
}

fn a_service(is_admin: bool) -> (Bench, meh_link::shared::ToolOwner) {
    use meh_link::{
        api::connectors::{Act, ConnectorState, WayIn},
        shared::{Connector, McpServer, ProjectScope},
    };
    let mut bench = bench();
    let id = meh_proto::id::ConnectorId::made_at(7);
    turns_admin(&mut bench, is_admin);
    bench.actor.board.index.beneath(|index| {
        let acme = Connector {
            name: "Acme".into(),
            server: McpServer::Http {
                url: "https://mcp.acme.dev/mcp".into(),
                secrets: Default::default(),
                sign_in: true,
            },
            used_in: ProjectScope::default(),
        };
        index.state.connectors.insert(id, acme);
        let state = ConnectorState {
            way_in: WayIn::SignedIn {
                who: None,
                since_ms: None,
            },
            can: vec![Act::SignOut, Act::SwitchAccount],
            ..ConnectorState::default()
        };
        index.connectors.insert(id, state);
    });
    bench.heard();
    (bench, id.into())
}

fn acts(bench: &mut Bench, owner: meh_link::shared::ToolOwner, kind: &str) {
    bench.ask(json!({"ask": "act_on_service", "owner": owner, "act": {"type": kind}}));
}

#[test]
fn a_phone_signs_out_checks_and_switches_through_its_gateway() {
    use meh_link::api::connectors::{SignOut, TryConnector};
    let (mut bench, owner) = a_service(true);
    let checks = |bench: &Bench| {
        let board = &bench.actor.board;
        board.is_doing(|its: &TryConnector| its.connector == owner)
    };
    let leaves = |bench: &Bench| {
        let board = &bench.actor.board;
        board.is_doing(|its: &SignOut| its.connector == owner)
    };
    acts(&mut bench, owner, "check");
    assert!(checks(&bench));
    acts(&mut bench, owner, "switch_account");
    assert!(!checks(&bench), "signing in stops the check");
    assert_eq!(bench.actor.sign_ins.in_browser(), Some(owner));
    acts(&mut bench, owner, "sign_out");
    assert!(!leaves(&bench), "not while the browser is open");

    bench.ask(json!({"ask": "stop_sign_in"}));
    acts(&mut bench, owner, "check");
    acts(&mut bench, owner, "sign_out");
    assert!(leaves(&bench) && !checks(&bench));
    acts(&mut bench, owner, "add_key");
    let heard = bench.heard();
    assert!(
        !heard.iter().any(|said| said["heard"] == "permission_sheet"),
        "the gateway doesn't offer it"
    );
}

#[test]
fn a_phone_without_admin_only_switches_the_account() {
    use meh_link::api::connectors::{SignOut, TryConnector};
    let (mut bench, owner) = a_service(false);
    for kind in ["sign_out", "check", "add_key"] {
        acts(&mut bench, owner, kind);
        assert_eq!(
            bench.trouble(),
            DOESNT_MANAGE.trim_end_matches('.'),
            "{kind}"
        );
    }
    let board = &bench.actor.board;
    assert!(!board.is_doing(|_: &SignOut| true) && !board.is_doing(|_: &TryConnector| true));
    acts(&mut bench, owner, "switch_account");
    assert_eq!(bench.actor.sign_ins.in_browser(), Some(owner));
}

fn turns_admin(bench: &mut Bench, on: bool) {
    let own = bench.actor.own().expect("paired");
    bench.actor.board.index.beneath(|index| {
        let kind = meh_link::pairing::DeviceKind::Phone;
        let key = DeviceKey::generate().public();
        let mut phone = meh_link::shared::Device::new("phone".into(), kind, key);
        phone.turn(meh_link::api::Scope::Admin, on);
        index.state.devices.insert(own, phone);
    });
}

fn service_pages(bench: &mut Bench) -> Vec<Value> {
    bench.actor.flush();
    bench.actor.settle();
    let heard = bench.heard().into_iter();
    heard.filter(|said| said["heard"] == "service").collect()
}

fn service_page_with(bench: &mut Bench, is_it: impl Fn(&Value) -> bool) -> Value {
    loop {
        if let Some(page) = service_pages(bench).into_iter().rfind(&is_it) {
            return page;
        }
        bench.happens();
    }
}

#[test]
fn a_phone_shows_scopes_and_tools_only_while_it_has_admin_and_gets_in() {
    use meh_client::link::stub_gateway::Says;
    use meh_link::api::{connectors::ConnectorPage, tools::ConnectorTools};
    let (mut bench, owner) = a_service(true);
    bench.actor.board.index.beneath(|index| {
        for its in index.connectors.values_mut() {
            (its.page, its.has_answered) = ("1".into(), true);
        }
    });
    let says = Says::with(|name, _| match name {
        "GetConnector" => Ok(json!(ConnectorPage {
            page: "1".into(),
            tools: vec!["find".into()],
            scopes: vec!["read".into()],
            ..ConnectorPage::default()
        })),
        "GetConnectorTools" => Ok(json!(ConnectorTools::default())),
        _ => Ok(Value::Null),
    });
    let runtime = bench.actor.runtime.clone();
    let within = runtime.enter();
    bench.actor.board.connects(says.link());
    drop(within);
    turns_admin(&mut bench, true);
    let index = Box::new(bench.actor.board.index.clone());
    bench.actor.board.hears(News::All { index });
    bench.ask(json!({"ask": "in_front"}));
    let look = json!({"ask": "look_at_service", "owner": owner});
    bench.ask(look.clone());
    let has_scopes = |page: &Value| page["access"]["brief"] == "read";
    let page = service_page_with(&mut bench, has_scopes);
    assert_eq!(page["tools"]["all"][0]["name"], "find");

    let is_empty = |page: &Value| page["access"].is_null() && page["tools"].is_null();
    turns_admin(&mut bench, false);
    let pages = service_pages(&mut bench);
    assert!(pages.len() == 1 && is_empty(&pages[0]), "{pages:?}");
    turns_admin(&mut bench, true);
    service_page_with(&mut bench, has_scopes);

    bench.actor.told(Told::Suspended);
    let pages = service_pages(&mut bench);
    assert!(pages.len() == 1 && is_empty(&pages[0]), "{pages:?}");
    bench.ask(json!({"ask": "look_at_service"}));
    bench.ask(look);
    assert_eq!(service_pages(&mut bench), [Value::Null; 0], "still blocked");
    let index = Box::new(bench.actor.board.index.clone());
    bench.actor.told(Told::News(News::All { index }));
    service_page_with(&mut bench, has_scopes);

    bench.ask(json!({"ask": "look_at_service"}));
    turns_admin(&mut bench, false);
    assert_eq!(service_pages(&mut bench), [Value::Null; 0], "it's closed");
}

const AUTHORIZE: &str = "https://acme.dev/oauth/authorize?state=b";

fn provider_stages(bench: &Bench) -> Vec<Value> {
    let heard = bench.heard().into_iter();
    heard
        .filter(|said| said["heard"] == "provider_sign_in")
        .collect()
}

fn not_done(why: &str, code: Option<ErrorCode>) -> NotDone {
    NotDone {
        problem: Box::new(Problem::once("Couldn't sign in", why)),
        why: why.to_owned(),
        code,
        may_have_arrived: false,
    }
}

fn next_done(bench: &mut Bench, is_it: impl Fn(&Done) -> bool) -> Done {
    let runtime = bench.actor.runtime.clone();
    loop {
        let next = meh_testing::soon(bench.done.recv());
        let done = runtime.block_on(next).expect("it runs");
        if is_it(&done) {
            return done;
        }
    }
}

fn starts_in_the_browser(bench: &mut Bench, run: u64) -> String {
    use meh_link::api::provider_keys::ProviderSignInStarted;

    let profile = ProfileId::made_at(14);
    bench.ask(json!({
        "ask": "start_provider_sign_in", "provider": "acme", "profile": profile,
    }));
    assert_eq!(provider_stages(bench)[0]["stage"], "starting");
    let is_open = |done: &Done| matches!(done, Done::ProviderCallbackServerOpened(..));
    let opened = next_done(bench, is_open);
    let Done::ProviderCallbackServerOpened(attempt, _, Some(server)) = &opened else {
        panic!("it listens");
    };
    let (attempt, redirect) = (*attempt, server.redirect());
    bench.actor.finished(opened);
    let started = ProviderSignInStarted {
        run,
        url: AUTHORIZE.into(),
        code: String::new(),
        expires_at_ms: 999_999,
    };
    let began = Some(Ok(Arc::new(started)));
    bench
        .actor
        .finished(Done::ProviderSignInBegan(attempt, "acme".into(), began));
    let waiting = provider_stages(bench);
    assert_eq!(waiting[0]["stage"], "waiting");
    assert_eq!(waiting[0]["url"], AUTHORIZE);
    assert_eq!(waiting[0]["code"], Value::Null, "there's none to enter");
    redirect
}

fn browser_goes_to(bench: &Bench, address: &str) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let rest = address.strip_prefix("http://").expect("a loopback address");
    let (host, path) = rest.split_once('/').expect("a path");
    let goes = async {
        let mut stream = tokio::net::TcpStream::connect(host).await?;
        let asks = format!("GET /{path} HTTP/1.1\r\nhost: {host}\r\n\r\n");
        stream.write_all(asks.as_bytes()).await?;
        let mut page = String::new();
        stream.read_to_string(&mut page).await?;
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        Ok(())
    };
    bench.actor.runtime.block_on(meh_testing::soon(goes))
}

#[test]
fn a_provider_that_comes_back_to_the_phone_is_finished_without_the_sheet() {
    let mut bench = bench();
    let redirect = starts_in_the_browser(&mut bench, 42);
    let back = format!("{redirect}?code=a&state=b");
    browser_goes_to(&bench, &back).expect("it listens");
    let came = next_done(&mut bench, |done| {
        matches!(done, Done::ProviderCameBack(..))
    });
    let Done::ProviderCameBack(42, said) = &came else {
        panic!("it's of that sign-in");
    };
    assert_eq!(*said, back);
    bench.actor.finished(came);
    let is_it = |its: &FinishProviderSignIn| its.run == 42 && its.back.0 == back;
    assert!(bench.actor.board.is_doing(is_it));

    let lost = || {
        let why = not_done("the connection to the gateway was lost", None);
        Done::ProviderFinished(42, Some(Err(why)))
    };
    let offline = Standing::Offline("nothing answered".into());
    bench.actor.set_standing(offline);
    provider_stages(&bench);
    bench.actor.finished(lost());
    assert_eq!(provider_stages(&bench), [Value::Null; 0], "it's still open");
    bench
        .actor
        .board
        .stops(|its: &FinishProviderSignIn| its.run == 42);
    assert!(!bench.actor.board.is_doing(is_it));
    let mut index = Index::default();
    index.provider_sign_ins.insert(
        "42".into(),
        ProviderSignIn {
            run: 42,
            provider: "acme".into(),
            key: None,
            url: String::new(),
            code: String::new(),
            expires_at_ms: 999_999,
            is: ProviderSignInIs::Waiting,
        },
    );
    bench.actor.told(Told::News(News::All {
        index: Box::new(index),
    }));
    assert!(bench.actor.board.is_doing(is_it), "it's sent once more");
    let waiting = provider_stages(&bench);
    assert!(waiting.iter().all(|said| said["url"] == AUTHORIZE));

    let refused = not_done("that sign-in is no longer active", Some(ErrorCode::Refused));
    bench
        .actor
        .finished(Done::ProviderFinished(42, Some(Err(refused))));
    let failed = provider_stages(&bench);
    assert_eq!(failed[0]["stage"], "failed");
    assert_eq!(failed[0]["why"], "that sign-in is no longer active");

    bench.ask(json!({"ask": "finish_provider_sign_in", "back": back}));
    let heard = bench.heard();
    let reply = heard.iter().find(|said| said["heard"] == "reply");
    let reply = reply.expect("a reply");
    assert_eq!(reply["error"], "This sign-in is no longer active");
}

#[test]
fn a_provider_sign_in_you_leave_stops_listening() {
    let mut bench = bench();
    let redirect = starts_in_the_browser(&mut bench, 43);
    bench.ask(json!({"ask": "end_provider_sign_in"}));
    let is_closed = async || {
        let address = redirect.strip_prefix("http://").expect("an address");
        let (host, _) = address.split_once('/').expect("a path");
        tokio::net::TcpStream::connect(host).await.is_err()
    };
    let closes = meh_testing::until(is_closed, |closed| *closed);
    bench.actor.runtime.block_on(closes);
    let late = Done::ProviderCameBack(43, format!("{redirect}?code=a&state=b"));
    bench.actor.finished(late);
    assert_eq!(provider_stages(&bench), [Value::Null; 0]);
}

#[test]
fn a_late_answer_to_one_you_left_keeps_the_next_one_listening() {
    use meh_link::api::provider_keys::ProviderSignInStarted;

    let mut bench = bench();
    starts_in_the_browser(&mut bench, 44);
    bench.ask(json!({"ask": "end_provider_sign_in"}));
    bench.ask(json!({
        "ask": "start_provider_sign_in", "provider": "acme", "profile": ProfileId::made_at(14),
    }));
    let is_open = |done: &Done| matches!(done, Done::ProviderCallbackServerOpened(..));
    let opened = next_done(&mut bench, is_open);
    let Done::ProviderCallbackServerOpened(attempt, _, Some(server)) = &opened else {
        panic!("it listens");
    };
    let (attempt, redirect) = (*attempt, server.redirect());
    bench.actor.finished(opened);
    provider_stages(&bench);
    let began = |attempt, run| {
        let started = ProviderSignInStarted {
            run,
            url: AUTHORIZE.into(),
            code: String::new(),
            expires_at_ms: 999_999,
        };
        Done::ProviderSignInBegan(attempt, "acme".into(), Some(Ok(Arc::new(started))))
    };
    bench.actor.finished(began(attempt - 1, 45));
    assert_eq!(provider_stages(&bench), [Value::Null; 0]);
    bench.actor.finished(began(attempt, 46));
    assert_eq!(provider_stages(&bench)[0]["run"], 46);
    browser_goes_to(&bench, &format!("{redirect}?error=access_denied")).expect("it listens");
    let is_back = |done: &Done| matches!(done, Done::ProviderCameBack(46, _));
    next_done(&mut bench, is_back);
}
