use super::*;
use crate::gateway::bench::{Bench, Laptop, Worker};
use meh_link::{
    api::{Hidden, Report, Scope, What, members::RemoveDevice},
    shared::Profile,
};
use meh_proto::profile::{Account, Model};

const PASTES: Harness = Harness::IN_MEH[0];
const SHOWS_ONE: Harness = Harness::IN_MEH[1];
const PAGE: &str = "https://claude.ai/oauth/authorize?a=1";
const ASKS: &str = "Paste code here if prompted > ";
const REFUSED: &str = "Couldn't log in: That code wasn't accepted.\r\n";

struct Office {
    bench: Bench,
    works: tokio::task::JoinHandle<()>,
    laptop: Laptop,
    atlas: Worker,
}

fn a_page() -> String {
    format!("If the browser didn't open, visit:\r\n{PAGE}\r\n\r\n{ASKS}")
}

fn found(email: &str) -> FoundAccount {
    let account = Account::Subscription {
        email: Some(email.into()),
        plan: None,
        organization: None,
    };
    let opus = Model {
        id: "opus".into(),
        name: "Opus".into(),
        description: String::new(),
        efforts: vec![],
        default_effort: None,
        is_default: true,
        is_older: false,
    };
    FoundAccount {
        harness: PASTES,
        account,
        models: vec![opus],
    }
}

fn is_the(asked: impl Fn(&WorkerCommand) -> bool) -> impl Fn(&What) -> bool {
    move |what| matches!(what, What::Worker(its) if asked(&its.command))
}

fn begins(what: &What) -> bool {
    is_the(|its| matches!(its, WorkerCommand::BeginAgentSignIn(_)))(what)
}

fn does(of: &str, action: fn(&TerminalAction) -> bool) -> impl Fn(&What) -> bool {
    is_the(
        move |its| matches!(its, WorkerCommand::Terminal(its) if its.terminal == of && action(&its.action)),
    )
}

fn closes(terminal: &str) -> impl Fn(&What) -> bool {
    does(terminal, |its| matches!(its, TerminalAction::Close))
}

async fn is_to_begin(of: &mut Worker) -> (u64, String) {
    loop {
        let order = of.next_order().await;
        if let What::Worker(its) = order.what
            && let WorkerCommand::BeginAgentSignIn(begin) = its.command
        {
            return (order.id, terminal_of_sign_in(begin.id));
        }
    }
}

fn asks_who(what: &What) -> bool {
    is_the(|its| matches!(its, WorkerCommand::WhoSignedIn(_)))(what)
}

fn a_sign_in(profile: ProfileId, device: DeviceId) -> SignInToAgent {
    SignInToAgent {
        profile,
        device,
        harness: PASTES,
        group: None,
        habitat: None,
    }
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let atlas = Worker::joins(&bench.gateway, 2);
        let works = tokio::spawn(bench.gateway.clone().works());
        Self {
            bench,
            works,
            laptop,
            atlas,
        }
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    async fn starts(&self, asked: SignInToAgent) -> Result<u64> {
        start(
            self.bench.gateway.clone(),
            self.caller(),
            asked,
            |_, _, _| None,
        )
        .await
    }

    async fn sends(&self, profile: ProfileId, code: &str) -> Result<()> {
        let code = Hidden(code.to_owned());
        let asked = SendAgentSignInCode {
            profile,
            run: None,
            code,
        };
        send_code(self.bench.gateway.clone(), self.caller(), asked).await
    }

    async fn is_to_begin(&mut self) -> (u64, String) {
        is_to_begin(&mut self.atlas).await
    }

    async fn opens(&mut self) -> String {
        let (order, terminal) = self.is_to_begin().await;
        self.answers(order, &Began::Opened);
        terminal
    }

    fn drops(&self) {
        let gateway = &self.bench.gateway;
        gateway.unlink(self.atlas.id, self.atlas.link);
    }

    fn answers(&self, order: u64, its: &impl serde::Serialize) {
        self.atlas.answers(&self.bench.gateway, order, its);
    }

    async fn is_read(&mut self, terminal: &str, shown: &str) {
        let reads = does(terminal, |its| matches!(its, TerminalAction::Read));
        let order = self.atlas.is_asked(reads).await;
        let bytes = Bytes(shown.as_bytes().to_vec());
        self.answers(order, &Some(TerminalChunk { at: 0, bytes }));
    }

    fn says(&self, terminal: &str, at: usize, words: &str) {
        let chunk = TerminalChunk {
            at: at as u64,
            bytes: Bytes(words.as_bytes().to_vec()),
        };
        let terminal = terminal.to_owned();
        let gateway = &self.bench.gateway;
        self.atlas
            .reports(gateway, Report::Terminal { terminal, chunk });
    }

    async fn who_is(&mut self, found: Option<FoundAccount>) {
        let order = self.atlas.is_asked(asks_who).await;
        self.answers(order, &found);
    }

    async fn types_the_code(&mut self, terminal: &str, profile: ProfileId) {
        let gateway = self.bench.gateway.clone();
        let caller = self.caller();
        let code = Hidden("abc#123\n".into());
        let asked = SendAgentSignInCode {
            profile,
            run: None,
            code,
        };
        let sending = tokio::spawn(send_code(gateway, caller, asked));
        let types = does(
            terminal,
            |its| matches!(its, TerminalAction::Type { bytes } if bytes.0 == b"abc#123\r"),
        );
        let order = self.atlas.is_asked(types).await;
        self.answers(order, &None::<TerminalChunk>);
        meh_testing::soon(sending).await.unwrap().unwrap();
    }

    fn shown(&self, profile: ProfileId) -> Option<AgentSignInIs> {
        let index = self.bench.gateway.index();
        index.agent_sign_ins.get(&profile).map(|its| its.is.clone())
    }

    async fn comes_to(&self, profile: ProfileId, is: AgentSignInIs) {
        let now = async || self.shown(profile);
        meh_testing::until(now, |its| *its == Some(is.clone())).await;
    }

    async fn is_open(&self, profile: ProfileId, codes_refused: usize) {
        let open = AgentSignInIs::Open {
            url: PAGE.into(),
            code: None,
            codes_refused,
        };
        self.comes_to(profile, open).await;
    }

    async fn fails(&self, profile: ProfileId, why: &str) {
        let why = why.to_owned();
        self.comes_to(profile, AgentSignInIs::Failed { why }).await;
    }

    async fn is_opened(&mut self, profile: ProfileId) -> String {
        let on = self.atlas.id;
        self.starts(a_sign_in(profile, on)).await.unwrap();
        let terminal = self.opens().await;
        self.is_read(&terminal, &a_page()).await;
        self.is_open(profile, 0).await;
        terminal
    }

    fn profiles(&self) -> BTreeMap<ProfileId, Profile> {
        self.bench.gateway.index().state.profiles.into_known()
    }
}

fn why<T: std::fmt::Debug>(refused: Result<T>) -> String {
    refused.unwrap_err().to_string()
}

#[tokio::test]
async fn it_ends_with_a_profile_also_when_no_app_looks_any_more() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let asked = SignInToAgent {
        group: Some("Work".into()),
        ..a_sign_in(id, office.atlas.id)
    };
    office.starts(asked).await.unwrap();
    let one = office.opens().await;
    let (first, rest) = (&a_page()[..20], &a_page()[20..]);
    office.is_read(&one, first).await;
    office.comes_to(id, AgentSignInIs::Starting).await;
    office.says("another", 0, "not its");
    office.says(&one, 20, rest);
    office.is_open(id, 0).await;

    office.types_the_code(&one, id).await;
    office.comes_to(id, AgentSignInIs::Checking).await;
    office.says(&one, 0, "");
    office.who_is(Some(found("dana@acme.dev"))).await;
    office
        .comes_to(id, AgentSignInIs::Done { profile: id })
        .await;
    let its = &office.profiles()[&id];
    assert_eq!(its.group.as_deref(), Some("Work"));
    let models = &office.bench.gateway.index().models[&id];
    assert_eq!(models.all[0].model.id, "opus");
}

#[tokio::test]
async fn a_page_with_a_code_to_enter_there_needs_nothing_from_an_app() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let asked = SignInToAgent {
        harness: SHOWS_ONE,
        ..a_sign_in(id, office.atlas.id)
    };
    office.starts(asked).await.unwrap();
    let one = office.opens().await;
    let page = "https://auth.openai.com/codex/device";
    let shown = format!("Open this link\r\n  {page}\r\n\r\nEnter this code\r\n  AB12-CD34E\r\n");
    office.is_read(&one, &shown).await;
    let open = AgentSignInIs::Open {
        url: page.into(),
        code: Some("AB12-CD34E".into()),
        codes_refused: 0,
    };
    office.comes_to(id, open).await;
    assert_eq!(why(office.sends(id, "abc").await), NOT_OPEN);
}

#[tokio::test]
async fn an_account_that_was_there_before_isnt_taken_for_it() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    office.says(&one, 0, "");
    office.who_is(None).await;
    office.fails(id, NOBODY).await;
    assert!(office.profiles().is_empty());

    office.starts(a_sign_in(id, office.atlas.id)).await.unwrap();
    let order = office.atlas.is_asked(begins).await;
    let found = found("dana@acme.dev");
    office.answers(order, &Began::SignedIn { found });
    office
        .comes_to(id, AgentSignInIs::Done { profile: id })
        .await;
}

#[tokio::test]
async fn signing_in_again_is_only_for_the_account_it_had() {
    let mut office = Office::new();
    let [one, two] = [1, 2].map(ProfileId::made_at);
    let signs_in = async |office: &mut Office, id, email: &str| {
        let terminal = office.is_opened(id).await;
        office.says(&terminal, 0, "");
        office.who_is(Some(found(email))).await;
    };
    signs_in(&mut office, one, "dana@acme.dev").await;
    let done = AgentSignInIs::Done { profile: one };
    office.comes_to(one, done.clone()).await;

    signs_in(&mut office, one, "sam@client.co").await;
    let is_over = async || office.shown(one).unwrap();
    let is = meh_testing::until(is_over, AgentSignInIs::is_over).await;
    let AgentSignInIs::Failed { why } = is else {
        panic!("{is:?}")
    };
    assert!(why.contains("isn't dana@acme.dev"), "{why}");

    signs_in(&mut office, two, "dana@acme.dev").await;
    office.comes_to(two, done).await;
    assert_eq!(office.profiles().len(), 1);
}

#[tokio::test]
async fn a_refused_code_gets_a_new_page_but_not_for_ever() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let mut terminal = office.is_opened(id).await;
    for tries in 0..=BEGINS_AGAIN {
        if tries > 0 {
            terminal = office.opens().await;
            office.is_read(&terminal, &a_page()).await;
            office.is_open(id, tries).await;
        }
        office.types_the_code(&terminal, id).await;
        office.says(&terminal, a_page().len(), REFUSED);
        office.says(&terminal, 0, "");
        office.who_is(None).await;
    }
    office.fails(id, "That code wasn't accepted.").await;
    assert!(office.atlas.wasnt_asked(begins));
}

#[tokio::test]
async fn whatever_else_goes_wrong_isnt_blamed_on_the_code() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    office.types_the_code(&one, id).await;
    let down = "Couldn't log in: Request failed with status code 503";
    office.says(&one, a_page().len(), down);
    office.says(&one, 0, "");
    office.who_is(None).await;
    office
        .fails(id, "Request failed with status code 503")
        .await;
    assert!(office.atlas.wasnt_asked(begins));
}

#[tokio::test]
async fn an_agent_that_asks_again_by_itself_is_open_again() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    office.types_the_code(&one, id).await;
    let sent = office.sends(id, "abc#123").await;
    assert_eq!(why(sent), NOT_OPEN, "one code at a time");
    let at = a_page().len();
    office.says(&one, at, ASKS);
    office.says(&one, at + ASKS.len(), REFUSED);
    office.says(&one, at + ASKS.len() + REFUSED.len(), ASKS);
    office.is_open(id, 1).await;
    office.types_the_code(&one, id).await;
}

#[tokio::test]
async fn a_link_that_drops_ends_nothing() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    let gateway = office.bench.gateway.clone();
    gateway.unlink(office.atlas.id, office.atlas.link);
    let (_, mut news) = gateway.news();
    assert!(why(office.sends(id, "abc#123").await).contains("gpu-2"));
    office.is_open(id, 0).await;
    assert!(news.try_recv().is_err(), "no app takes it for a new page");

    office.atlas.comes_back(&gateway);
    office.is_read(&one, &a_page()).await;
    office.says(&one, a_page().len() + 50, "after some it missed");
    office.is_read(&one, &a_page()).await;
    office.says(&one, 0, "");
    office.atlas.is_asked(asks_who).await;
    gateway.unlink(office.atlas.id, office.atlas.link);
    office.atlas.comes_back(&gateway);
    office.who_is(Some(found("dana@acme.dev"))).await;
    office
        .comes_to(id, AgentSignInIs::Done { profile: id })
        .await;
}

#[tokio::test]
async fn a_code_for_the_page_before_isnt_typed_into_the_next_one() {
    let mut office = Office::new();
    let gateway = office.bench.gateway.clone();
    let id = ProfileId::made_at(1);
    office.is_opened(id).await;
    let before = gateway.index().agent_sign_ins[&id].run;
    office.is_opened(id).await;
    assert!(gateway.index().agent_sign_ins[&id].run > before);
    let asked = SendAgentSignInCode {
        profile: id,
        run: Some(before),
        code: Hidden("abc#123".into()),
    };
    let sent = send_code(gateway, office.caller(), asked).await;
    assert_eq!(why(sent), NOT_OPEN);
    office.is_open(id, 0).await;
}

async fn ends(gateway: &Gateway, caller: Caller, profile: ProfileId, run: u64) {
    let asked = EndAgentSignIn { profile, run };
    end(gateway.clone(), caller, asked).await.unwrap();
}

#[tokio::test]
async fn one_thats_cancelled_while_its_checked_is_given_up_on_the_device() {
    let mut office = Office::new();
    let gateway = office.bench.gateway.clone();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    office.types_the_code(&one, id).await;
    office.says(&one, 0, "");
    let late = office.atlas.is_asked(asks_who).await;
    let run = gateway.index().agent_sign_ins[&id].run;
    ends(&gateway, office.caller(), id, run).await;
    office.atlas.is_asked(closes(&one)).await;
    office.answers(late, &Some(found("dana@acme.dev")));
    office.fails(id, ENDED).await;
    assert!(office.profiles().is_empty());
}

#[tokio::test]
async fn another_app_joins_a_sign_in_and_starting_over_replaces_it() {
    let mut office = Office::new();
    let mut other = Worker::joins(&office.bench.gateway, 3);
    let gateway = office.bench.gateway.clone();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    let run = gateway.index().agent_sign_ins[&id].run;
    let phone = Laptop::joins(&gateway).id;
    let phone = gateway.lets_in(phone, &[Scope::Admin]).unwrap();
    let asked = a_sign_in(id, office.atlas.id);
    let joined = start(gateway.clone(), phone, asked, |_, _, _| None).await;
    assert_eq!(joined.unwrap(), run);
    office.is_open(id, 0).await;
    assert!(office.atlas.wasnt_asked(begins));

    let next = office.starts(a_sign_in(id, office.atlas.id)).await.unwrap();
    assert!(next > run, "an app can tell the new one from the last");
    office.atlas.is_asked(closes(&one)).await;
    ends(&gateway, office.caller(), id, run).await;
    office.comes_to(id, AgentSignInIs::Starting).await;

    let last = office.starts(a_sign_in(id, other.id)).await.unwrap();
    let (late, terminal) = is_to_begin(&mut other).await;
    ends(&gateway, office.caller(), id, last).await;
    office.fails(id, ENDED).await;
    other.answers(&gateway, late, &Began::Opened);
    other.is_asked(closes(&terminal)).await;
}

#[tokio::test]
async fn a_link_that_drops_while_it_opens_changes_nothing() {
    let mut office = Office::new();
    let gateway = office.bench.gateway.clone();
    let id = ProfileId::made_at(1);
    office.starts(a_sign_in(id, office.atlas.id)).await.unwrap();
    let (_, first) = office.is_to_begin().await;
    office.drops();
    office.atlas.comes_back(&gateway);
    assert_eq!(office.opens().await, first, "it's the same terminal");
    office.is_read(&first, &a_page()).await;
    office.is_open(id, 0).await;

    office.drops();
    let id = ProfileId::made_at(2);
    office.starts(a_sign_in(id, office.atlas.id)).await.unwrap();
    let is_over = async || office.shown(id).unwrap();
    let is = meh_testing::until(is_over, AgentSignInIs::is_over).await;
    let is_off = matches!(&is, AgentSignInIs::Failed { why } if why.contains("gpu-2"));
    assert!(is_off, "one that's off from the start says so: {is:?}");
}

#[tokio::test]
async fn one_the_gateway_stopped_while_it_opened_is_closed_too() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    office.starts(a_sign_in(id, office.atlas.id)).await.unwrap();
    let (_, terminal) = office.is_to_begin().await;
    drop(office.bench.gateway.stands_still().await.unwrap());
    office.atlas.is_asked(closes(&terminal)).await;
    office.fails(id, STOPPED).await;
}

#[tokio::test]
async fn the_late_end_of_a_terminal_isnt_the_next_ones() {
    let mut office = Office::new();
    let gateway = office.bench.gateway.clone();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    office.types_the_code(&one, id).await;
    office.says(&one, a_page().len(), REFUSED);
    office.drops();
    office.atlas.comes_back(&gateway);
    let reads = does(&one, |its| matches!(its, TerminalAction::Read));
    let order = office.atlas.is_asked(reads).await;
    let result = Err(Failure::from("that terminal has closed"));
    let closed = Report::Answer { order, result };
    office.atlas.reports(&gateway, closed);
    let order = office.atlas.is_asked(asks_who).await;
    office.says(&one, 0, "");
    office.answers(order, &None::<FoundAccount>);
    let two = office.opens().await;
    office.is_read(&two, &a_page()).await;
    office.is_open(id, 1).await;
    assert!(office.atlas.wasnt_asked(asks_who));
}

#[tokio::test]
async fn a_refusal_that_comes_with_what_was_missed_is_the_codes() {
    let mut office = Office::new();
    let gateway = office.bench.gateway.clone();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    office.drops();
    office.atlas.comes_back(&gateway);
    let reads = does(&one, |its| matches!(its, TerminalAction::Read));
    let order = office.atlas.is_asked(reads).await;
    office.types_the_code(&one, id).await;
    let bytes = Bytes(format!("{}{REFUSED}{ASKS}", a_page()).into_bytes());
    office.answers(order, &Some(TerminalChunk { at: 0, bytes }));
    office.is_open(id, 1).await;
}

#[tokio::test]
async fn what_belongs_to_a_removed_app_ends_with_it() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    let device = office.laptop.id;
    office.bench.gateway.set(RemoveDevice { device }).unwrap();
    office.atlas.is_asked(closes(&one)).await;
    assert_eq!(office.shown(id), None);
}

#[tokio::test]
async fn it_ends_by_itself_and_only_stays_listed_for_a_while() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    meh_testing::passes(WITHOUT_A_NEW_STAGE).await;
    let order = office.atlas.is_asked(closes(&one)).await;
    office.fails(id, TOOK_TOO_LONG).await;
    office.answers(order, &None::<TerminalChunk>);
    let gateway = &office.bench.gateway;
    let its = key(id, gateway.index().agent_sign_ins[&id].run);
    let is_closing = async || {
        let under_way = gateway.with(|core| core.view().work(|work| work.joins(&its)));
        under_way.is_some()
    };
    meh_testing::until(is_closing, |is_closing| !is_closing).await;
    office.works.abort();
    let begins = async |at_ms: u64| {
        let begun = gateway.with(|core| core.view().work(|work| work.begin(gateway, at_ms)));
        let is_its = |of| of == Kind::AgentSignIns;
        begun.into_iter().find(|begun| is_its(begun.key.of))
    };
    let stays = STAYS_LISTED.as_millis() as u64;
    assert!(begins(now_ms() + stays / 2).await.is_none());
    let leaves = begins(now_ms() + stays).await.unwrap();
    assert_eq!(leaves.runs.await.unwrap(), Next::Never);
    assert_eq!(office.shown(id), None);
}

#[tokio::test]
async fn one_the_gateway_stopped_says_so_once_it_goes_on() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let one = office.is_opened(id).await;
    let gateway = office.bench.gateway.clone();
    let still = gateway.stands_still().await.unwrap();
    drop(still);
    office.atlas.is_asked(closes(&one)).await;
    office.fails(id, STOPPED).await;
    let again = office.starts(a_sign_in(id, office.atlas.id)).await;
    again.unwrap();
    office.atlas.is_asked(begins).await;
}

#[tokio::test]
async fn only_so_many_are_open_and_only_so_many_stay_listed() {
    let mut office = Office::new();
    let on = office.atlas.id;
    let ids: Vec<_> = (0..=MOST_OPEN as u64).map(ProfileId::made_at).collect();
    let (ninth, open) = ids.split_last().unwrap();
    for id in open {
        office.starts(a_sign_in(*id, on)).await.unwrap();
    }
    let refused = why(office.starts(a_sign_in(*ninth, on)).await);
    assert!(refused.contains("too many sign-ins"), "{refused}");
    let has_ended = async |office: &mut Office, id| {
        let order = office.atlas.is_asked(begins).await;
        let result = Err(Failure::from("no room"));
        let gateway = &office.bench.gateway;
        office
            .atlas
            .reports(gateway, Report::Answer { order, result });
        office.fails(id, "no room").await;
    };
    for id in open {
        has_ended(&mut office, *id).await;
    }
    let first = ProfileId::made_at(99);
    let run = office.starts(a_sign_in(first, on)).await.unwrap();
    office.atlas.is_asked(begins).await;
    for at in 0..MOST_OVER as u64 {
        let id = ProfileId::made_at(100 + at);
        office.starts(a_sign_in(id, on)).await.unwrap();
        has_ended(&mut office, id).await;
    }
    ends(&office.bench.gateway, office.caller(), first, run).await;
    office.fails(first, ENDED).await;
    let listed = office.bench.gateway.index().agent_sign_ins;
    assert_eq!(listed.len(), MOST_OVER);
    let mine: Vec<_> = office.bench.gateway.with(|core| {
        let view = core.view();
        view.mine::<State>().sign_ins.runs.keys().copied().collect()
    });
    let listed_too: Vec<_> = listed.keys().copied().collect();
    assert_eq!(listed_too, mine);
    assert!(open.iter().all(|id| !listed.contains_key(id)));
}

#[test]
fn a_code_is_one_line_of_a_sane_length() {
    assert_eq!(cleaned(" 4/abc\u{7}\nmore").unwrap(), "4/abc");
    assert!(why(cleaned(" \n")).contains("paste the code"));
    assert!(why(cleaned(&"a".repeat(LONGEST_SENT + 1))).contains("too long"));
}
