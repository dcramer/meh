use super::{delivering::Queue, *};
use crate::shared::api::{Relay, ToThread};
use meh_link::{
    api::{
        Hidden, SuggestionAct,
        extensions::DeviceScope,
        mcp::Links,
        settings::Change,
        threads::{ActOnSuggestion, GiveSecret},
    },
    placement,
};
use meh_proto::{
    extension::SINCE_AGENTS,
    id::{SecretRequestId, SuggestionId},
};
use meh_testing::PatchSummary as _;

const OFF: &str = "Codex was removed";

impl Home {
    pub(super) fn turns(&self, on: bool) {
        let extension = Harness::Codex.slug().to_owned();
        let change = Change::TurnExtension { extension, on };
        self.gateway.set(change).unwrap();
    }

    pub(super) fn runs_on(&self, devices: &[DeviceId]) {
        let codex = Harness::Codex.slug();
        let change = Change::RunExtensionOn {
            extension: codex.to_owned(),
            from: self.gateway.index().state.runs_on(codex).clone(),
            runs_on: DeviceScope::only(devices.iter().copied()),
        };
        self.gateway.set(change).unwrap();
    }

    fn is_working(&self) {
        let mut summary = self.its();
        summary.patch("running", true);
        self.has(&self.near, &[(self.start.id, summary)]);
    }
}

fn why<T: std::fmt::Debug>(refused: Result<T>) -> String {
    refused.unwrap_err().to_string()
}

#[tokio::test]
async fn an_agent_thats_off_gets_no_thread_message_or_answer_from_any_app() {
    let home = Home::new();
    home.lists();
    home.turns(false);
    let mut another = home.start.clone();
    another.id = ThreadId::made_at(2);
    for on in [Where::Anywhere, Where::Computer { id: home.near.id }] {
        let start = StartThread {
            on,
            ..another.clone()
        };
        let started = starts(&home.gateway, None, start, None, None).await;
        assert_eq!(why(started), OFF);
    }
    assert_eq!(why(home.writes(None).await), OFF);
    let from_a_thread = Sent {
        id: *WRITTEN,
        content: vec![Block::text("Go on")],
        from: None,
        asked_by: None,
        seen: None,
    };
    let sent = send_or_queue(&home.gateway, None, home.start.id, from_a_thread, None);
    assert_eq!(why(sent.await), OFF);
}

#[tokio::test]
async fn a_message_that_waited_for_its_device_isnt_sent_to_an_agent_thats_off() {
    let mut queue = Queue::while_its_off();
    queue.writes(queue.laptop(), 1, "Go on", Some(5)).await;
    queue.home.turns(false);
    let why = Some(format!("{OFF}."));
    meh_testing::until(async || queue.why_not(), |all| *all == [why.clone()]).await;
    queue.home.turns(true);
    queue.comes_back_at(5);
    queue.nothing_comes().await;
    assert_eq!(queue.why_not(), [why], "sending it again is up to you");
}

#[tokio::test]
async fn a_device_from_before_agents_is_told_to_stop_and_a_newer_one_does_it_itself() {
    let mut home = Home::new();
    home.works();
    let first_to_know = Links {
        knows_extensions: SINCE_AGENTS,
        ..Links::OURS
    };
    home.near.comes_back_as(&home.gateway, first_to_know);
    home.is_working();
    home.turns(false);
    meh_testing::comes_to_rest().await;
    assert!(home.near.wasnt_asked(is_told(ThreadCommand::Stop)));

    home.turns(true);
    let older = Links {
        knows_extensions: SINCE_AGENTS - 1,
        ..Links::OURS
    };
    home.near.comes_back_as(&home.gateway, older);
    home.is_working();
    home.turns(false);
    let stops = home.near.is_asked(is_told(ThreadCommand::Stop));
    let order = stops.await;
    home.near.answers(&home.gateway, order, &());
}

#[tokio::test]
async fn a_device_from_before_agents_doesnt_go_on_once_a_limit_is_over() {
    let mut home = Home::new();
    home.works();
    let older = Links {
        knows_extensions: SINCE_AGENTS - 1,
        ..Links::OURS
    };
    home.near.comes_back_as(&home.gateway, older);
    let mut summary = home.its();
    summary.patch("paused_until_ms", 9);
    summary.patch("auto_resume", true);
    home.has(&home.near, &[(home.start.id, summary)]);
    home.turns(false);
    let wont = ThreadCommand::DontResume { until_ms: None };
    home.near.is_asked(is_told(wont)).await;
}

#[tokio::test]
async fn a_key_isnt_passed_on_while_nobody_can_use_it() {
    let home = Home::new();
    home.lists();
    let device = || {
        let given = GiveSecret {
            thread: home.start.id,
            request: SecretRequestId::made_at(1),
            value: Some(Hidden("k1".into())),
        };
        home.gateway
            .with(|core| Relay::<ToThread>::device(&given, &core.view()))
    };
    assert_eq!(device().unwrap(), home.near.id);
    home.turns(false);
    assert_eq!(why(device()), OFF);
}

#[tokio::test]
async fn only_no_to_a_suggestion_gets_through_while_its_agent_is_off() {
    let home = Home::new();
    home.lists();
    home.turns(false);
    let device = |act| {
        let asked = ActOnSuggestion {
            thread: home.start.id,
            suggestion: SuggestionId::made_at(1),
            act,
        };
        home.gateway
            .with(|core| Relay::<ToThread>::device(&asked, &core.view()))
    };
    for act in [SuggestionAct::Here, SuggestionAct::Start] {
        assert_eq!(why(device(act)), OFF);
    }
    assert_eq!(device(SuggestionAct::Dismiss).unwrap(), home.near.id);
}

#[tokio::test]
async fn an_agent_isnt_set_up_where_its_off() {
    let home = Home::new();
    home.runs_on(&[home.far.id]);
    let view = |on: DeviceId| {
        let index = home.gateway.with(|core| core.view().index().clone());
        placement::why_agent_is_off(&index, Some(on), Harness::Codex)
    };
    assert_eq!(view(home.near.id).unwrap(), "Codex is off on gpu-2");
    assert_eq!(view(home.far.id), None);
}

#[tokio::test]
async fn an_agent_starts_threads_only_where_you_let_it_run() {
    let home = Home::new();
    home.lists();
    home.runs_on(&[home.far.id]);
    assert_eq!(why(home.writes(None).await), "Codex is off on gpu-2");
    let mut start = home.start.clone();
    (start.id, start.on) = (ThreadId::made_at(2), Where::Computer { id: home.near.id });
    let started = starts(&home.gateway, None, start, None, None).await;
    assert_eq!(why(started), "Codex is off on gpu-2");
}

#[tokio::test]
async fn a_message_behind_a_change_isnt_sent_to_an_agent_thats_off_either() {
    let queue = Queue::while_its_off();
    queue.writes(queue.laptop(), 1, "Go on", Some(5)).await;
    queue.home.renames("Fix it").await.unwrap();
    queue.home.turns(false);
    let why = Some(format!("{OFF}."));
    meh_testing::until(async || queue.why_not(), |all| *all == [why.clone()]).await;
}
