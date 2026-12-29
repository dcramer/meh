use super::*;
use crate::{
    client_state::{ClientState, Happened, Notice, Stores},
    drafts::{Of, Posted},
    link::stub_gateway::Says,
};
use meh_link::{
    api::{
        Hidden,
        exports::{RemoveExport, SetExport},
        notifications::SayHere,
        profiles::{EndAgentSignIn, FinishChatGptSignIn, SendAgentSignInCode},
    },
    shared::ExportTo,
};
use meh_proto::id::{DeviceId, ProfileId};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

type Went = Result<u32>;

#[derive(Clone)]
struct AddsAccount {
    name: &'static str,
    ends: Arc<tokio::sync::Mutex<UnboundedReceiver<Went>>>,
    said: Option<Posted>,
}

impl Act for AddsAccount {
    type Answer = u32;

    const NAME: &'static str = "AddsAccount";

    fn same_as(&self) -> Option<String> {
        (self.name != "New each time").then(|| self.name.to_owned())
    }

    fn to(&self, _: &Index) -> String {
        format!("add {}", self.name)
    }

    fn said(&self) -> Option<&Posted> {
        self.said.as_ref()
    }

    fn but(&self, answer: &u32, _: &Index) -> Vec<Problem> {
        let problem = Problem::once("Added, but not everywhere", "atlas is off");
        (*answer == 13).then_some(problem).into_iter().collect()
    }

    fn go(&self, goes: Goes) -> BoxFuture<Went> {
        let ends = self.ends.clone();
        Box::pin(async move {
            goes.opens_page("https://sign.in".to_owned());
            let answer = ends.lock().await.recv().await.expect("the test holds it");
            let is_unsure = answer.as_ref().is_err_and(may_have_arrived);
            goes.is_unsure.store(is_unsure, Ordering::Release);
            answer
        })
    }
}

fn is_named(name: &'static str) -> impl Fn(&AddsAccount) -> bool {
    move |its| its.name == name
}

struct Bench {
    board: ClientState,
    happened: UnboundedReceiver<Happened>,
    ends: UnboundedSender<Went>,
    act: AddsAccount,
}

fn act(name: &'static str) -> (AddsAccount, UnboundedSender<Went>) {
    let (ends, ended) = unbounded_channel();
    let ends_with = Arc::new(tokio::sync::Mutex::new(ended));
    let act = AddsAccount {
        name,
        ends: ends_with,
        said: None,
    };
    (act, ends)
}

fn link() -> Link {
    Arc::<Says>::default().link()
}

impl Bench {
    fn new() -> Self {
        let (mut board, happened) = ClientState::new(Stores::memory());
        board.connects(link());
        board.reaches();
        let (act, ends) = act("Work");
        Self {
            board,
            happened,
            ends,
            act,
        }
    }

    fn which(&self) -> impl Fn(&AddsAccount) -> bool + use<> {
        is_named(self.act.name)
    }

    fn goes_on(&mut self) -> Vec<Notice> {
        let mut notices = vec![];
        while let Ok(it) = self.happened.try_recv() {
            notices.extend(self.board.happened(it));
        }
        notices
    }

    async fn until_over(&mut self) -> Vec<Notice> {
        let mut notices = vec![];
        while self.board.is_doing(self.which()) {
            let it = self.happened.recv().await.expect("the board is there");
            notices.extend(self.board.happened(it));
        }
        notices.extend(self.goes_on());
        notices.retain(|it| !matches!(it, Notice::Opens(_) | Notice::Drawings(_)));
        notices
    }
}

fn lost() -> Went {
    Err(ClientError::Lost)
}

fn refused(code: ErrorCode) -> Went {
    let message = "atlas took too long".to_owned();
    Err(ClientError::Refused { code, message })
}

fn problem(what: &str, why: &str) -> Notice {
    Notice::Problem(Problem::once(what, why))
}

#[tokio::test]
async fn it_goes_once_and_a_view_that_opens_again_finds_it() {
    let mut bench = Bench::new();
    let first = bench.board.does(bench.act.clone());
    let second = bench.board.does(bench.act.clone());
    drop(first);
    bench.ends.send(Ok(7)).unwrap();
    assert_eq!(bench.until_over().await, vec![]);
    assert_eq!(second.ended().await, Some(Ok(Arc::new(7))));
    assert!(!bench.board.is_doing(bench.which()));
}

#[tokio::test]
async fn another_one_of_its_kind_goes_beside_it() {
    let mut bench = Bench::new();
    let (home, _ends) = act("Home");
    let _work = bench.board.does(bench.act.clone());
    assert!(!bench.board.is_doing(is_named("Home")));
    let _home = bench.board.does(home.clone());
    bench.ends.send(Ok(7)).unwrap();
    bench.until_over().await;
    assert!(bench.board.is_doing(is_named("Home")));
}

#[tokio::test]
async fn one_thats_new_each_time_doesnt_join() {
    let mut bench = Bench::new();
    let (first, ends) = act("New each time");
    let one = bench.board.does(first.clone());
    let two = bench.board.does(first);
    ends.send(Ok(1)).unwrap();
    ends.send(Ok(2)).unwrap();
    bench.act.name = "New each time";
    bench.until_over().await;
    let ended = [one.ended().await, two.ended().await];
    let mut ended = ended.map(|it| *it.unwrap().unwrap());
    ended.sort_unstable();
    assert_eq!(ended, [1, 2]);
}

#[tokio::test]
async fn a_failure_nobody_heard_is_told_once() {
    let mut bench = Bench::new();
    drop(bench.board.does(bench.act.clone()));
    bench.ends.send(refused(ErrorCode::Refused)).unwrap();
    let told = problem("Couldn't add Work", "atlas took too long");
    assert_eq!(bench.until_over().await, vec![told]);

    let (one, two) = (
        bench.board.does(bench.act.clone()),
        bench.board.does(bench.act.clone()),
    );
    bench.ends.send(refused(ErrorCode::Refused)).unwrap();
    assert_eq!(bench.until_over().await, vec![]);
    assert!(one.ended().await.unwrap().is_err());
    one.is_heard();
    drop((one, two));
    assert_eq!(bench.goes_on(), vec![], "one window showed it");
}

#[tokio::test]
async fn whoever_left_while_it_failed_still_hears_of_it() {
    let mut bench = Bench::new();
    let doing = bench.board.does(bench.act.clone());
    bench.ends.send(refused(ErrorCode::Refused)).unwrap();
    assert_eq!(bench.until_over().await, vec![]);
    drop(doing);
    let told = problem("Couldn't add Work", "atlas took too long");
    assert_eq!(bench.goes_on(), vec![told]);
}

#[tokio::test]
async fn one_that_may_have_arrived_says_so() {
    for (went, why) in [
        (lost(), "your gateway didn't answer"),
        (refused(ErrorCode::TooSlow), "atlas took too long"),
    ] {
        let mut bench = Bench::new();
        let why = why.replace("your gateway", &bench.board.gateway_name());
        let doing = bench.board.does(bench.act.clone());
        bench.ends.send(went).unwrap();
        bench.until_over().await;
        let not_done = doing.ended().await.unwrap().unwrap_err();
        assert!(not_done.may_have_arrived);
        assert_eq!(not_done.why, why);
        drop(doing);
        let why = format!("meh tried to add Work, but {why}");
        assert_eq!(bench.goes_on(), vec![problem("That may have worked", &why)]);
    }
}

#[tokio::test]
async fn while_away_it_doesnt_start() {
    let mut bench = Bench::new();
    bench.board.is_cut_off();
    let doing = bench.board.does(bench.act.clone());
    assert!(!bench.board.is_doing(bench.which()));
    let not_done = doing.ended().await.unwrap().unwrap_err();
    assert!(!not_done.may_have_arrived);
    let why = format!("can't reach {}", bench.board.gateway_name());
    assert_eq!(not_done.why, why);
}

#[tokio::test]
async fn a_drop_doesnt_end_whats_going() {
    let mut bench = Bench::new();
    let doing = bench.board.does(bench.act.clone());
    bench.board.is_cut_off();
    assert!(bench.board.is_doing(bench.which()));
    bench.board.reaches();
    bench.ends.send(Ok(7)).unwrap();
    bench.until_over().await;
    assert_eq!(doing.ended().await, Some(Ok(Arc::new(7))));
}

#[tokio::test]
async fn one_that_was_stopped_or_left_its_gateway_says_nothing() {
    let moves: [fn(&mut Bench); 3] = [
        |bench| bench.board.stops(is_named("Work")),
        |bench| bench.board.connects(link()),
        |bench| bench.board.forgets(),
    ];
    for moves in moves {
        let mut bench = Bench::new();
        let doing = bench.board.does(bench.act.clone());
        bench.ends.send(lost()).unwrap();
        moves(&mut bench);
        assert!(!bench.board.is_doing(bench.which()));
        assert_eq!(doing.ended().await, None);
        drop(doing);
        meh_testing::comes_to_rest().await;
        let problems = bench.goes_on().into_iter();
        let problems = problems.filter(|it| matches!(it, Notice::Problem(_)));
        assert_eq!(problems.count(), 0);
    }
}

#[tokio::test]
async fn a_failure_at_another_gateway_isnt_told_at_this_one() {
    let mut bench = Bench::new();
    let doing = bench.board.does(bench.act.clone());
    bench.ends.send(refused(ErrorCode::Refused)).unwrap();
    bench.until_over().await;
    bench.board.connects(link());
    assert_eq!(doing.ended().await, None);
    drop(doing);
    let problems = bench.goes_on().into_iter();
    let problems = problems.filter(|it| matches!(it, Notice::Problem(_)));
    assert_eq!(problems.count(), 0);
}

#[derive(Clone)]
struct Counts(Arc<Mutex<usize>>);

impl Act for Counts {
    type Answer = ();

    const NAME: &'static str = "Counts";

    fn to(&self, _: &Index) -> String {
        "count".to_owned()
    }

    fn go(&self, _: Goes) -> BoxFuture<Result<()>> {
        let all = self.0.clone();
        Box::pin(async move {
            *all.lock().unwrap() += 1;
            Ok(())
        })
    }
}

#[tokio::test]
async fn one_thats_stopped_before_it_began_never_begins() {
    let mut bench = Bench::new();
    let counts = Counts(Arc::default());
    let doing = bench.board.does(counts.clone());
    bench.board.stops(|_: &Counts| true);
    assert_eq!(doing.ended().await, None);
    meh_testing::comes_to_rest().await;
    assert_eq!(*counts.0.lock().unwrap(), 0);
}

#[tokio::test]
async fn it_opens_a_page_and_a_view_that_comes_later_finds_it() {
    let mut bench = Bench::new();
    let _doing = bench.board.does(bench.act.clone());
    assert_eq!(bench.board.page_of(bench.which()), None);
    let it = bench.happened.recv().await.unwrap();
    let page = "https://sign.in";
    assert_eq!(bench.board.happened(it), vec![Notice::Opens(page.into())]);
    assert_eq!(bench.board.page_of(bench.which()), Some(page));
}

#[tokio::test]
async fn what_was_said_stays_until_its_there() {
    let thread = ThreadId::made_at(1);
    let of = Of::Field {
        thread,
        on: "comment".into(),
    };
    for (went, left) in [(lost(), "Looks good"), (Ok(7), "")] {
        let mut bench = Bench::new();
        bench.board.types(&of, "Looks good");
        bench.act.said = bench.board.drafts().says(&of, "Looks good");
        assert!(bench.act.said.is_some());
        drop(bench.board.does(bench.act.clone()));
        bench.ends.send(went).unwrap();
        bench.until_over().await;
        assert_eq!(bench.board.drafts().text(&of), left);
    }
}

#[tokio::test]
async fn done_with_something_to_add_says_it() {
    let mut bench = Bench::new();
    let doing = bench.board.does(bench.act.clone());
    bench.ends.send(Ok(13)).unwrap();
    let told = problem("Added, but not everywhere", "atlas is off");
    assert_eq!(bench.until_over().await, vec![told]);
    assert!(doing.ended().await.unwrap().is_ok());
}

impl Repeats for SayHere {}

async fn hears(all: Vec<Result<()>>, within: Duration) -> (Result<()>, bool, usize) {
    let says = Arc::<Says>::default();
    all.into_iter()
        .for_each(|it| says.will_say(it.map(|()| Value::Null)));
    let goes = Goes::new(says.link(), |_| ());
    let answer = goes.tell_again(SayHere::default(), within).await;
    (answer, goes.is_unsure(), says.asked().len())
}

fn away() -> Result<()> {
    let address = "atlas".to_owned();
    Err(ClientError::Unreachable { address })
}

#[tokio::test(start_paused = true)]
async fn what_may_be_told_again_is_until_it_hears() {
    let all = vec![Err(ClientError::Lost), away(), Ok(())];
    let (answer, is_unsure, asked) = hears(all, FOR_A_DROP).await;
    assert!(answer.is_ok() && !is_unsure);
    assert_eq!(asked, 3);
}

#[tokio::test(start_paused = true)]
async fn what_may_be_told_once_goes_again_only_if_it_wasnt_sent() {
    let says = Arc::<Says>::default();
    let ok = || Ok(Value::Null);
    let all = [away().map(|()| Value::Null), Err(ClientError::Lost), ok()];
    all.into_iter().for_each(|it| says.will_say(it));
    let goes = Goes::new(says.link(), |_| ());
    let answer = goes.tell(SayHere::default()).await;
    assert!(matches!(answer, Err(ClientError::Lost)));
    assert!(goes.is_unsure());
    assert_eq!(says.asked().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn it_doesnt_forget_that_an_earlier_try_may_have_arrived() {
    let all = vec![Err(ClientError::Lost), away(), away(), away()];
    let (answer, is_unsure, asked) = hears(all, Duration::from_millis(2_500)).await;
    assert!(matches!(answer, Err(ClientError::Unreachable { .. })));
    assert!(is_unsure);
    assert_eq!(asked, 3, "a second apart, and none after its time");
}

#[tokio::test(start_paused = true)]
async fn a_refusal_ends_it_but_the_try_before_may_have_worked() {
    let no = || {
        let message = "no".to_owned();
        let code = ErrorCode::Refused;
        Err(ClientError::Refused { code, message })
    };
    let all = vec![Err(ClientError::Lost), no()];
    let (answer, is_unsure, asked) = hears(all, FOR_A_DROP).await;
    assert!(answer.is_err() && is_unsure);
    assert_eq!(asked, 2);
}

#[tokio::test]
async fn a_sign_in_that_came_back_finishes_even_while_away() {
    let says = Arc::<Says>::default();
    let profile = ProfileId::made_at(1);
    says.will_say(Ok(json!(profile)));
    let (mut board, mut happened) = ClientState::new(Stores::memory());
    board.connects(says.link());
    board.is_cut_off();
    let doing = board.does(FinishChatGptSignIn {
        back: Hidden("/callback?code=1".to_owned()),
        device: DeviceId::made_at(2),
        profile,
        group: None,
    });
    let answers = async {
        while let Some(it) = happened.recv().await {
            board.happened(it);
        }
    };
    tokio::select! {
        ended = doing.ended() => assert_eq!(ended, Some(Ok(Arc::new(profile)))),
        () = answers => panic!("the board is there"),
    }
}

#[tokio::test]
async fn what_someone_chooses_next_stops_what_they_chose_before() {
    let (mut board, _happened) = ClientState::new(Stores::memory());
    board.connects(link());
    let to = |address: &str| SetExport {
        to: ExportTo::Sentry {
            dsn: address.to_owned(),
        },
        key: None,
    };
    let first = board.does(to("first"));
    let second = board.does(to("second").said_as("send your threads to Sentry"));
    assert_eq!(first.ended().await, None);
    assert!(board.is_doing(|its: &SetExport| its.to == to("second").to));
    let third = board.does(to("third"));
    assert_eq!(second.ended().await, None);
    assert!(board.is_doing(|its: &SetExport| its.to == to("third").to));

    board.change(RemoveExport::default());
    assert_eq!(third.ended().await, None);
    assert!(!board.is_doing(|_: &SetExport| true));
    let last = board.does(to("last").said_as("send your threads to Sentry"));
    board.change(RemoveExport::default());
    assert_eq!(last.ended().await, None);
}

#[tokio::test]
async fn a_code_isnt_sent_once_its_sign_in_ends() {
    let (mut board, _happened) = ClientState::new(Stores::memory());
    board.connects(link());
    let profile = ProfileId::made_at(1);
    let [sends, others] = [7, 8].map(|run| {
        let (run, code) = (Some(run), Hidden("abc".to_owned()));
        board.does(SendAgentSignInCode { profile, run, code })
    });
    board.ends_agent_sign_in(EndAgentSignIn { profile, run: 7 });
    assert_eq!(sends.ended().await, None);
    assert!(board.is_doing(|its: &SendAgentSignInCode| its.run == Some(8)));
    drop(others);
}

#[tokio::test]
async fn space_updates_and_icon_uploads_apply_immediately_without_clobbering_newer_news() {
    use meh_link::{
        api::{
            News,
            spaces::{SetSpaceIcon, SpaceChange, SpaceIconOverride, UpdateSpace},
        },
        icons::Icon,
        pairing::Bytes,
        shared::ProjectIconOverride,
    };

    let says = Arc::<Says>::default();
    let (mut board, mut happened) = ClientState::new(Stores::memory());
    board.connects(says.link());
    board.reaches();

    let space = SpaceId::made_at(10);
    let initial = crate::space_icon::tests::space(1, "Home");
    let mut index = Index::default();
    index.state.advanced.spaces = true;
    index.spaces.insert(space, initial.clone());
    board.hears(News::All {
        index: Box::new(index),
    });

    let tinted = SpaceIconOverride {
        base: ProjectIconOverride {
            tint: Some(3),
            ..ProjectIconOverride::default()
        },
        glyph: Some("rocket".into()),
    };
    let updated = SpaceSummary {
        icon: Some(tinted.clone()),
        ..initial.clone()
    };
    says.will_say(Ok(serde_json::to_value(&updated).unwrap()));
    let doing = board.does(UpdateSpace {
        space,
        changes: vec![SpaceChange::Icon {
            icon: Some(tinted.clone()),
        }],
    });
    let mut notices = vec![];
    while board.is_doing(|_: &UpdateSpace| true) {
        let it = happened.recv().await.unwrap();
        notices.extend(board.happened(it));
    }
    assert_eq!(doing.ended().await, Some(Ok(Arc::new(updated.clone()))));
    assert!(notices.contains(&Notice::SpacesChanged));
    assert_eq!(board.index.spaces[&space].icon.as_ref(), Some(&tinted));

    let uploaded = Icon {
        sum: "sum-red".into(),
        fades_on_dark: false,
        fades_on_light: true,
    };
    says.will_say(Ok(serde_json::to_value(&uploaded).unwrap()));
    let doing = board.does(SetSpaceIcon {
        space,
        bytes: Bytes(vec![1, 2, 3]),
    });
    let mut notices = vec![];
    while board.is_doing(|_: &SetSpaceIcon| true) {
        let it = happened.recv().await.unwrap();
        notices.extend(board.happened(it));
    }
    assert_eq!(doing.ended().await, Some(Ok(Arc::new(uploaded.clone()))));
    assert!(notices.contains(&Notice::SpacesChanged));
    assert_eq!(
        board.index.spaces[&space]
            .icon
            .as_ref()
            .and_then(|it| it.base.image.as_ref()),
        Some(&uploaded)
    );
    assert_eq!(
        board.index.spaces[&space]
            .icon
            .as_ref()
            .and_then(|it| it.glyph.as_deref()),
        None
    );

    says.holds(<UpdateSpace as Endpoint>::NAME);
    let stale_reply = SpaceSummary {
        icon: Some(SpaceIconOverride {
            base: ProjectIconOverride {
                tint: Some(1),
                ..ProjectIconOverride::default()
            },
            glyph: None,
        }),
        ..initial.clone()
    };
    let doing = board.does(UpdateSpace {
        space,
        changes: vec![SpaceChange::Icon {
            icon: stale_reply.icon.clone(),
        }],
    });
    let newer = SpaceSummary {
        icon: Some(SpaceIconOverride {
            base: ProjectIconOverride {
                tint: Some(5),
                ..ProjectIconOverride::default()
            },
            glyph: Some("sparkles".into()),
        }),
        ..initial
    };
    board.hears(News::Space {
        space,
        summary: Some(Box::new(newer.clone())),
    });
    says.will_say_to(
        <UpdateSpace as Endpoint>::NAME,
        Ok(serde_json::to_value(&stale_reply).unwrap()),
    );
    let mut notices = vec![];
    while board.is_doing(|_: &UpdateSpace| true) {
        let it = happened.recv().await.unwrap();
        notices.extend(board.happened(it));
    }
    assert_eq!(doing.ended().await, Some(Ok(Arc::new(stale_reply))));
    assert!(
        !notices.contains(&Notice::SpacesChanged),
        "stale reply should not emit SpacesChanged"
    );
    assert_eq!(board.index.spaces[&space], newer);

    says.holds(<UpdateSpace as Endpoint>::NAME);
    says.holds(<SetSpaceIcon as Endpoint>::NAME);
    let rename = SpaceSummary {
        name: "Lab".into(),
        ..newer.clone()
    };
    let renaming = board.does(UpdateSpace {
        space,
        changes: vec![SpaceChange::Name { name: "Lab".into() }],
    });
    let uploading = board.does(SetSpaceIcon {
        space,
        bytes: Bytes(vec![4, 5, 6]),
    });
    let blue = Icon {
        sum: "sum-blue".into(),
        fades_on_dark: false,
        fades_on_light: false,
    };
    says.will_say_to(
        <SetSpaceIcon as Endpoint>::NAME,
        Ok(serde_json::to_value(&blue).unwrap()),
    );
    let mut notices = vec![];
    while board.is_doing(|_: &SetSpaceIcon| true) {
        let it = happened.recv().await.unwrap();
        notices.extend(board.happened(it));
    }
    assert_eq!(uploading.ended().await, Some(Ok(Arc::new(blue.clone()))));
    assert!(notices.contains(&Notice::SpacesChanged));
    assert_eq!(
        board.index.spaces[&space].icon,
        Some(SpaceIconOverride::from_image(blue.clone()))
    );

    says.will_say_to(
        <UpdateSpace as Endpoint>::NAME,
        Ok(serde_json::to_value(&rename).unwrap()),
    );
    let mut notices = vec![];
    while board.is_doing(|_: &UpdateSpace| true) {
        let it = happened.recv().await.unwrap();
        notices.extend(board.happened(it));
    }
    assert_eq!(renaming.ended().await, Some(Ok(Arc::new(rename))));
    assert!(
        !notices.contains(&Notice::SpacesChanged),
        "overlapping reply must not clobber already-applied local space act"
    );
    assert_eq!(
        board.index.spaces[&space].icon,
        Some(SpaceIconOverride::from_image(blue))
    );
}

#[tokio::test]
async fn space_rename_reply_preserves_existing_memory_hash_and_files_rev() {
    use meh_link::api::spaces::{SpaceChange, UpdateSpace};
    use meh_link::api::{Index, News, SpaceSummary};
    use meh_proto::id::SpaceId;

    let says = Arc::<Says>::default();
    let (mut board, mut happened) = ClientState::new(Stores::memory());
    board.connects(says.link());
    board.reaches();

    let space = SpaceId::made_at(20);
    let initial = SpaceSummary {
        memory_hash: Some("mem-hash-keep".into()),
        files_rev: 3,
        ..crate::space_icon::tests::space(1, "Home")
    };
    let mut index = Index::default();
    index.state.advanced.spaces = true;
    index.spaces.insert(space, initial.clone());
    board.hears(News::All {
        index: Box::new(index),
    });

    let older_reply = SpaceSummary {
        name: "Renamed".into(),
        memory_hash: None,
        files_rev: 0,
        ..initial
    };
    says.will_say(Ok(serde_json::to_value(&older_reply).unwrap()));
    let doing = board.does(UpdateSpace {
        space,
        changes: vec![SpaceChange::Name {
            name: "Renamed".into(),
        }],
    });
    while board.is_doing(|_: &UpdateSpace| true) {
        let it = happened.recv().await.unwrap();
        board.happened(it);
    }
    assert!(doing.ended().await.unwrap().is_ok());
    let after = &board.index.spaces[&space];
    assert_eq!(after.name, "Renamed");
    assert_eq!(after.memory_hash.as_deref(), Some("mem-hash-keep"));
    assert_eq!(after.files_rev, 3);
}
