use super::*;
use crate::{
    client_state::{Happened, Stores},
    link::stub_gateway::Says,
};
use meh_link::api::{Listed, News};
use meh_proto::{
    goal::Goal,
    id::{DeviceId, MessageId, ProfileId, ProjectId},
};
use meh_testing::thread_summary;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

const ASKED: &str = "GetThreadSkills";

fn thread(at: u64) -> Whose {
    let thread = ThreadId::made_at(at);
    Whose::Thread { thread }
}

fn there(name: &str, is_looking: bool) -> Value {
    json!({"skills": [{"name": name}], "is_all": !is_looking, "is_looking": is_looking})
}

struct Bench {
    board: ClientState,
    happened: UnboundedReceiver<Happened>,
    says: Arc<Says>,
    offers: Offers,
}

impl Bench {
    fn on(stores: Stores) -> Self {
        let (board, happened) = ClientState::new(stores);
        let says = Arc::<Says>::default();
        says.holds(ASKED);
        Self {
            board,
            happened,
            says,
            offers: Offers::default(),
        }
    }

    fn connected(stores: Stores) -> Self {
        let mut bench = Self::on(stores);
        bench.board.connects(bench.says.link());
        bench.hears();
        bench
    }

    fn hears(&mut self) {
        let index = Box::new(self.board.index.clone());
        self.board.hears(News::All { index });
    }

    fn names(&mut self, of: &Whose) {
        self.offers.follow(&self.board, Some((of.clone(), 0)));
    }

    async fn settles(&mut self) {
        loop {
            meh_testing::comes_to_rest().await;
            if let Some(there) = self.offers.keeps_up(&self.board) {
                self.offers.knows(there);
            }
            let Ok(happened) = self.happened.try_recv() else {
                return;
            };
            self.board.happened(happened);
        }
    }

    async fn says(&mut self, name: &str, is_looking: bool) {
        self.says.will_say_to(ASKED, Ok(there(name, is_looking)));
        self.settles().await;
    }

    fn waited(&self) -> Vec<bool> {
        let asked = self.says.asked_for().into_iter();
        let asked = asked.filter(|(name, _)| *name == ASKED);
        asked.map(|(_, body)| body["wait"] == true).collect()
    }

    fn offered(&self, of: &Whose) -> Option<String> {
        let menu = self.offers.menu(of, "/", 1)?;
        menu.choices.first().map(|choice| choice.written.clone())
    }
}

#[tokio::test]
async fn each_name_you_begin_asks_once_and_waits_for_what_the_agent_says() {
    let (mut bench, one) = (Bench::connected(Stores::memory()), thread(1));
    bench.names(&one);
    bench.settles().await;
    bench.names(&one);
    bench.settles().await;
    assert_eq!(bench.waited(), [false], "you're still typing it");
    bench.says("ship", true).await;
    assert_eq!(bench.offered(&one).unwrap(), "/ship ");
    assert_eq!(bench.waited(), [true]);
    bench.says("test", true).await;
    assert_eq!(bench.offered(&one).unwrap(), "/test ");
    assert_eq!(bench.waited(), [] as [bool; 0], "not over and over");

    bench.offers.follow(&bench.board, None);
    bench.names(&one);
    bench.settles().await;
    assert_eq!(bench.waited(), [false]);
    assert_eq!(bench.offered(&one).unwrap(), "/test ", "until it answers");
}

#[tokio::test]
async fn another_threads_skills_are_never_offered() {
    let mut bench = Bench::connected(Stores::memory());
    let (one, two) = (thread(1), thread(2));
    bench.names(&one);
    bench.says("ship", false).await;
    bench.names(&two);
    bench.settles().await;
    assert_eq!((bench.offered(&one), bench.offered(&two)), (None, None));
}

#[tokio::test]
async fn whats_been_offered_before_is_there_without_a_gateway() {
    let (stores, one) = (Stores::memory(), thread(1));
    let local = stores.local.clone();
    let mut bench = Bench::connected(stores);
    bench.names(&one);
    bench.says("given", true).await;
    bench.says("ship", false).await;
    let mut after = Bench::on(Stores {
        local,
        ..Stores::memory()
    });
    after.board.is_cut_off();
    after.names(&one);
    assert_eq!(after.offered(&one).unwrap(), "/ship ");
    assert_eq!(after.offers.why_none(&one), None);
    let two = thread(2);
    after.names(&two);
    assert_eq!(after.offered(&two), None);
    let why = after.offers.why_none(&two).unwrap();
    assert!(why.starts_with("Can't reach "), "{why}");
}

#[tokio::test]
async fn a_question_that_was_cut_off_is_asked_again_once_the_gateway_is_back() {
    let (mut bench, one) = (Bench::connected(Stores::memory()), thread(1));
    bench.names(&one);
    bench.settles().await;
    assert_eq!(bench.waited(), [false]);
    bench.hears();
    bench.settles().await;
    assert_eq!(bench.waited(), [false]);
    bench.says("ship", false).await;
    assert_eq!(bench.offered(&one).unwrap(), "/ship ");
}

#[tokio::test]
async fn a_pasted_command_asks_what_can_follow_it() {
    let (mut bench, one) = (Bench::connected(Stores::memory()), thread(1));
    let place = |bench: &Bench, text: &str| bench.offers.place(&one, text, text.len());
    assert_eq!(place(&bench, "/goal "), Some(6..6));
    assert_eq!(place(&bench, "a plain message"), None);
    bench.offers.follow(&bench.board, Some((one.clone(), 6)));
    let there = json!({
        "skills": [], "is_all": true, "commands": [{"name": "goal", "hint": "<goal>"}],
    });
    bench.says.will_say_to(ASKED, Ok(there));
    bench.settles().await;
    let menu = bench.offers.menu(&one, "/goal ", 6).unwrap();
    assert_eq!(menu.usage.unwrap().text, "/goal <goal>");
    assert!(bench.offers.names_a_command(&one, "/goal clear"));
    assert_eq!(place(&bench, "/etc hosts"), None, "it's no command");
}

#[test]
fn a_goal_that_gets_stuck_or_goes_asks_again() {
    let (id, mut index) = (ThreadId::made_at(1), Index::default());
    let asked = WantSkills {
        of: Whose::Thread { thread: id },
        wait: false,
    };
    let summary = thread_summary("Fix the race", ProfileId::made_at(1), 1);
    let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
    index.threads.insert(id, listed);
    let mut goal: Goal = serde_json::from_value(json!({
        "id": MessageId::made_at(1), "text": "All tests pass", "since_ms": 1, "turns": 1,
    }))
    .unwrap();
    let mut version = |goal: Option<&Goal>| {
        index.threads.get_mut(&id).unwrap().summary.goal = goal.cloned();
        asked.version(&index)
    };
    let (none, works) = (version(None), version(Some(&goal)));
    goal.turns = 2;
    assert!(
        works == version(Some(&goal)),
        "another turn changes nothing"
    );
    let stuck = json!({"why": "no_progress", "since_ms": 2});
    goal.stuck = Some(serde_json::from_value(stuck).unwrap());
    let stuck = version(Some(&goal));
    assert!(none != works && works != stuck && stuck != none);
}
