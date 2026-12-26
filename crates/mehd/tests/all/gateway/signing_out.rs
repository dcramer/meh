use super::{
    Asks, Net, Remote, change, finish_signing_in_to, keeps, remote_in, sets_key, sign_in_to,
    start_signing_in_to, tracker::Tracker, until,
};
use meh_link::{
    api::{
        Index, News,
        connectors::{RemoveConnectorKey, SignOut, SignedOut, WayIn},
    },
    client::{Client, ClientError, Stream},
    shared::McpServer,
};
use meh_proto::id::{ConnectorId, ThreadId};
use mehd::outpost::ServerTarget;

struct Bench {
    remote: Remote,
    tracker: Tracker,
    id: ConnectorId,
    news: Stream<News>,
    index: Index,
}

impl Bench {
    async fn new() -> Self {
        let tracker = Tracker::start().await;
        let remote = remote_in(Net::new().await).await;
        remote.net.works();
        let (news, index) = remote.ready().await;
        let id = ConnectorId::made_at(1);
        let server = McpServer::Http {
            url: format!("{}/mcp", tracker.at),
            secrets: Default::default(),
            sign_in: true,
        };
        let name = "Tracker".to_owned();
        change(&remote.app, [Asks::Connector { id, name, server }]).await;
        Self {
            remote,
            tracker,
            id,
            news,
            index,
        }
    }

    async fn signed_in() -> Self {
        let mut bench = Self::new().await;
        sign_in_to(&bench.remote.app, bench.id).await;
        bench.until_signed_in(true).await;
        bench
    }

    async fn until_signed_in(&mut self, is_in: bool) {
        let id = self.id;
        let is_so = |index: &Index| index.sign_ins.contains_key(&id) == is_in;
        until(&mut self.news, &mut self.index, is_so).await;
    }

    async fn until_way_in(&mut self, way_in: &WayIn) {
        let id = self.id;
        let is_so = |index: &Index| index.connectors[&id].way_in == *way_in;
        until(&mut self.news, &mut self.index, is_so).await;
    }

    async fn sign_out(&self) -> SignedOut {
        sign_out(&self.remote.app, self.id).await.unwrap()
    }

    async fn signs_out_while_its_renewed(&self) -> SignedOut {
        let held = self.tracker.holds("/token");
        let gateway = self.remote.net.gateway.clone();
        let renews = tokio::spawn(async move { gateway.renew_sign_ins().await });
        held.arrives().await;
        let (app, id) = (self.remote.app.clone(), self.id);
        let leaving = tokio::spawn(async move { sign_out(&app, id).await.unwrap() });
        meh_testing::until(async || self.is_signed_in(), |is_in| !is_in).await;
        assert!(self.may_still_be_let_in() && !self.keeps_tokens());
        assert!(self.tracker.seen.lock().unwrap().revoked.is_empty());
        held.goes_on();
        renews.await.unwrap();
        leaving.await.unwrap()
    }

    fn is_signed_in(&self) -> bool {
        let index = self.remote.net.gateway.index();
        index.sign_ins.contains_key(&self.id)
    }

    fn may_still_be_let_in(&self) -> bool {
        let index = self.remote.net.gateway.index();
        index
            .connectors
            .get(&self.id)
            .is_some_and(|its| its.may_still_be_live)
    }

    fn is_remembered_to_be_let_in(&self) -> bool {
        let after = self.remote.net.after_a_restart();
        after
            .connectors
            .get(&self.id)
            .is_some_and(|its| its.may_still_be_live)
    }

    async fn until_nothing_is_let_in(&self) {
        let asks = async || self.may_still_be_let_in();
        meh_testing::until(asks, |may| !may).await;
    }

    fn revokes(&self, does: bool) {
        self.tracker.seen.lock().unwrap().cant_revoke = !does;
    }

    fn keeps_tokens(&self) -> bool {
        keeps(&self.remote.net.dir.join("atlas"), "refresh-")
    }

    async fn until_a_thread_has_it(&self, thread: ThreadId, has_it: bool) {
        let outpost = &self.remote.outpost;
        let asks = async || {
            outpost
                .mcp_server(thread, &ServerTarget::by_name("Tracker"))
                .is_ok()
        };
        meh_testing::until(asks, |has| *has == has_it).await;
    }

    async fn until_revoked(&self, token: &str) {
        let revoked = async || self.tracker.seen.lock().unwrap().revoked.clone();
        meh_testing::until(revoked, |all| all.iter().any(|its| its == token)).await;
    }
}

async fn sign_out(app: &Client, connector: ConnectorId) -> Result<SignedOut, ClientError> {
    app.ask(SignOut {
        connector: connector.into(),
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_keeps_the_connector_and_takes_its_token_from_every_thread() {
    let mut bench = Bench::signed_in().await;
    let its = &bench.index.sign_ins[&bench.id];
    assert!(its.can_sign_out && its.since_ms.is_some());
    let thread = bench.remote.start("One").await;
    bench.until_a_thread_has_it(thread, true).await;

    let refused = sign_out(&bench.remote.client, bench.id).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("only a client can"), "{refused}");
    assert!(bench.is_signed_in());

    assert!(!bench.sign_out().await.may_still_be_live);
    bench.until_signed_in(false).await;
    bench.until_way_in(&WayIn::SignedOut).await;
    bench.until_a_thread_has_it(thread, false).await;
    assert!(bench.index.state.connectors.contains_key(&bench.id));
    assert!(!bench.keeps_tokens());
    assert_eq!(bench.tracker.seen.lock().unwrap().revoked, ["refresh-1"]);
    assert!(!bench.sign_out().await.may_still_be_live, "nothing's left");

    sign_in_to(&bench.remote.app, bench.id).await;
    bench.until_a_thread_has_it(thread, true).await;
    bench.until_signed_in(true).await;
    bench.sign_out().await;
    change(&bench.remote.app, [Asks::RemoveConnector(bench.id)]).await;
    let gateway = &bench.remote.net.gateway;
    let is_kept = async || gateway.index().connectors.contains_key(&bench.id);
    meh_testing::until(is_kept, |is_kept| !is_kept).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_is_remembered_over_a_restart() {
    let bench = Bench::signed_in().await;
    bench.sign_out().await;
    let after = bench.remote.net.after_a_restart();
    assert!(after.sign_ins.is_empty() && after.connectors[&bench.id].way_in == WayIn::SignedOut);
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_works_and_says_so_when_the_service_cant_be_told() {
    let mut bench = Bench::signed_in().await;
    bench.revokes(false);
    let held = bench.tracker.holds("/revoke");
    let (app, id) = (bench.remote.app.clone(), bench.id);
    let leaving = tokio::spawn(async move { sign_out(&app, id).await.unwrap() });
    held.arrives().await;
    bench.until_signed_in(false).await;
    assert!(!bench.keeps_tokens(), "it doesn't wait for the service");
    assert!(bench.may_still_be_let_in());
    assert!(bench.is_remembered_to_be_let_in(), "before it's asked");
    held.goes_on();
    assert!(leaving.await.unwrap().may_still_be_live);
    assert!(bench.may_still_be_let_in() && bench.is_remembered_to_be_let_in());

    bench.revokes(true);
    sign_in_to(&bench.remote.app, bench.id).await;
    bench.until_signed_in(true).await;
    assert!(bench.may_still_be_let_in(), "a new one doesn't end the old");
    assert!(bench.sign_out().await.may_still_be_live);
    assert_eq!(bench.tracker.seen.lock().unwrap().revoked, ["refresh-2"]);

    change(&bench.remote.app, [Asks::RemoveConnector(bench.id)]).await;
    bench.until_nothing_is_let_in().await;
    assert!(!bench.is_remembered_to_be_let_in());
}

#[tokio::test(flavor = "multi_thread")]
async fn access_is_no_longer_said_to_be_live_once_the_service_ended_it() {
    let bench = Bench::signed_in().await;
    let held = bench.tracker.holds("/revoke");
    let (app, id) = (bench.remote.app.clone(), bench.id);
    let leaving = tokio::spawn(async move { sign_out(&app, id).await });
    held.arrives().await;
    assert!(bench.may_still_be_let_in());
    leaving.abort();
    held.goes_on();
    bench.until_nothing_is_let_in().await;
    assert!(!bench.is_remembered_to_be_let_in());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_was_under_way_doesnt_outlast_signing_out() {
    let bench = Bench::new().await;
    let (app, id) = (bench.remote.app.clone(), bench.id);

    let held = bench.tracker.holds("/register");
    let starts = tokio::spawn({
        let app = app.clone();
        async move { start_signing_in_to(&app, id).await }
    });
    held.arrives().await;
    bench.sign_out().await;
    held.goes_on();
    let refused = starts.await.unwrap().unwrap_err().to_string();
    assert!(refused.contains("signed out"), "{refused}");

    let back = start_signing_in_to(&app, id).await.unwrap();
    bench.sign_out().await;
    let refused = finish_signing_in_to(&app, id, &back).await.unwrap_err();
    assert!(refused.to_string().contains("isn't open any more"));

    let back = start_signing_in_to(&app, id).await.unwrap();
    let held = bench.tracker.holds("/token");
    let finishes = tokio::spawn({
        let app = app.clone();
        async move { finish_signing_in_to(&app, id, &back).await }
    });
    held.arrives().await;
    assert!(bench.sign_out().await.may_still_be_live);
    held.goes_on();
    let refused = finishes.await.unwrap().unwrap_err().to_string();
    assert!(refused.contains("signed out"), "{refused}");
    bench.until_revoked("refresh-1").await;
    bench.until_nothing_is_let_in().await;
    assert!(!bench.is_signed_in() && !bench.keeps_tokens());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_sign_in_that_cant_be_ended_may_still_be_live() {
    let bench = Bench::new().await;
    bench.revokes(false);
    let (app, id) = (bench.remote.app.clone(), bench.id);
    let back = start_signing_in_to(&app, id).await.unwrap();
    let held = bench.tracker.holds("/token");
    let finishes = tokio::spawn(async move { finish_signing_in_to(&app, id, &back).await });
    held.arrives().await;
    bench.sign_out().await;
    let ends = bench.tracker.holds("/revoke");
    held.goes_on();
    ends.arrives().await;
    ends.goes_on();
    finishes.await.unwrap().unwrap_err();
    assert!(bench.may_still_be_let_in() && bench.is_remembered_to_be_let_in());
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_ends_what_a_renewal_that_was_under_way_got() {
    let bench = Bench::signed_in().await;
    let leaving = bench.signs_out_while_its_renewed().await;
    assert!(!leaving.may_still_be_live);
    assert_eq!(bench.tracker.seen.lock().unwrap().revoked, ["refresh-2"]);
    assert!(!bench.may_still_be_let_in() && !bench.is_remembered_to_be_let_in());
    assert!(!bench.is_signed_in() && !bench.keeps_tokens());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_that_cant_be_ended_may_still_be_live() {
    let bench = Bench::signed_in().await;
    bench.revokes(false);
    let leaving = bench.signs_out_while_its_renewed().await;
    assert!(leaving.may_still_be_live);
    assert!(bench.may_still_be_let_in() && bench.is_remembered_to_be_let_in());

    bench.revokes(true);
    sign_in_to(&bench.remote.app, bench.id).await;
    assert!(bench.sign_out().await.may_still_be_live);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_says_since_when_until_its_removed() {
    let mut bench = Bench::new().await;
    let id = bench.id;
    let server = McpServer::Command {
        command: "tickets".into(),
        args: vec![],
        secrets: vec!["KEY".into()],
    };
    let name = "Tickets".to_owned();
    change(&bench.remote.app, [Asks::Connector { id, name, server }]).await;
    let has_a_key = |index: &Index, has: bool| {
        let its = index.connectors.get(&id);
        its.is_some_and(|its| matches!(its.way_in, WayIn::Keys { .. }) == has)
    };
    until(&mut bench.news, &mut bench.index, |index| {
        has_a_key(index, false)
    })
    .await;
    let app = &bench.remote.app;
    for (value, has) in [("hush", true), ("", false)] {
        let (connector, name) = (id, "KEY".to_owned());
        match value {
            "" => app
                .ask(RemoveConnectorKey { connector, name })
                .await
                .unwrap(),
            _ => sets_key(app, id, "KEY", value).await,
        }
        until(&mut bench.news, &mut bench.index, |index| {
            has_a_key(index, has)
        })
        .await;
        let after = bench.remote.net.after_a_restart();
        let way_in = &bench.index.connectors[&id].way_in;
        assert_eq!(after.connectors[&id].way_in, *way_in);
        if let WayIn::Keys { each } = way_in {
            let key = &each[0];
            assert!(key.since_ms.is_some() && key.from.is_none() && key.on.is_none());
        }
    }
}
