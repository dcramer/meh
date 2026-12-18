use super::*;
use rand::{SeedableRng, rngs::StdRng, seq::IndexedRandom};
use tokio::{sync::Notify, time::timeout};

const AT_COMMIT: u64 = 30;
const LENGTH: usize = 12;
const STEPS: &str = "send, send, send, send, finish, finish, step, stop, refuse, recover, die, \
                     crash, finish vanish send, finish doubt send, quit, queue";
const ENDING: [&str; 4] = ["recover", "finish", "send", "finish"];
const STILL_OPEN: [(&str, &str, &str, &str); 2] = [
    ("#121", "hang", "hang send stop", "stop got no answer"),
    (
        "#143",
        "forget",
        "send send forget",
        r#"["m0", "m2"] is out of order"#,
    ),
];
const AGAIN: &str = "cargo nextest run --locked -p mehd -E 'test(no_history_)'";
const ONCE_NOTHING_ELSE_HAPPENS: Duration = Duration::from_secs(1);

type Prepare = Arc<dyn Fn(&mut Store) + Send + Sync>;

pub(super) struct History {
    database: PathBuf,
    prepare: Prepare,
    _keeps_it: Store,
    pub(super) fake: Fake,
    pub(super) worker: Worker,
    pub(super) thread: ThreadId,
    said: Vec<String>,
}

impl History {
    fn new() -> Self {
        let thread = ThreadId::made_at(1);
        let database = PathBuf::from(format!("file:{thread}?mode=memory&cache=shared"));
        Self::kept_in(thread, database, Arc::new(|_| {}))
    }

    pub(super) fn kept_in(thread: ThreadId, database: PathBuf, prepare: Prepare) -> Self {
        let mut store = Store::open(&database).unwrap();
        let created = EventKind::Created {
            title: "t".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: None,
        };
        let local = Local { ..Local::default() };
        let project = ProjectId::made_at(1);
        store
            .create(thread, project, 1, vec![created], &local)
            .unwrap();
        let fake = Fake::default();
        let mut script = fake.0.lock().unwrap();
        (script.steerable, script.steers_at_once) = (true, true);
        drop(script);
        Self {
            worker: Self::start(&database, &fake, &prepare),
            database,
            prepare,
            _keeps_it: store,
            fake,
            thread,
            said: vec![],
        }
    }

    fn start(database: &Path, fake: &Fake, prepare: &Prepare) -> Worker {
        let mut store = Store::open(database).unwrap();
        prepare(&mut store);
        Worker::start(store, Arc::new(fake.clone())).unwrap()
    }

    pub(super) fn runs(&self) -> bool {
        self.worker
            .summary(self.thread)
            .unwrap()
            .as_stored()
            .running
    }

    pub(super) fn has_agent(&self) -> bool {
        let script = self.fake.0.lock().unwrap();
        script.say.as_ref().is_some_and(|say| !say.is_closed())
    }

    fn agent_wont_take_the_next(&self, why: NotSent) {
        if self.has_agent() {
            let mut script = self.fake.0.lock().unwrap();
            script.wont_listen.get_or_insert(why);
        }
    }

    fn agent_is_gone(&self) {
        let mut script = self.fake.0.lock().unwrap();
        script.say = None;
        script.wont_listen.take_if(|why| *why != refused());
    }

    fn turn_began_at(&self) -> usize {
        let heard = self.fake.heard();
        let began = heard.iter().rposition(|told| told.starts_with("send"));
        began.filter(|_| self.runs()).unwrap_or(heard.len())
    }

    fn agent_forgets(&self, from: usize) {
        self.fake.0.lock().unwrap().heard.truncate(from);
    }

    pub(super) async fn take(&mut self, step: &str) {
        let script = || self.fake.0.lock().unwrap();
        match step {
            "send" => {
                let text = format!("m{}", self.said.len());
                let (content, person) = (vec![Block::text(&text)], Some(DeviceId::made_at(1)));
                let sent = self.worker.send(self.thread, content, person);
                sent.await.unwrap();
                self.said.push(text);
            }
            "finish" => {
                if self.runs() && self.has_agent() {
                    self.fake.say(finished(TurnEnd::Finished));
                }
            }
            "stop" => drop(self.worker.interrupt(self.thread).await),
            "forget" => {
                self.agent_forgets(self.turn_began_at() + 1);
                let _ = self.worker.interrupt(self.thread).await;
            }
            "step" => self.worker.tool_done(self.thread).await.unwrap(),
            "refuse" => {
                let mut script = script();
                (script.wont_listen, script.wont_steer) = (Some(refused()), Some(refused()));
            }
            "hang" => drop(script().starts_after.get_or_insert_default()),
            "recover" => {
                let mut script = script();
                (script.wont_listen, script.wont_steer) = (None, None);
                script
                    .starts_after
                    .take()
                    .as_deref()
                    .map(Notify::notify_one);
            }
            "die" => self.agent_is_gone(),
            "crash" => {
                if self.has_agent() {
                    self.agent_forgets(self.turn_began_at());
                }
                self.agent_is_gone();
            }
            "vanish" => self.agent_wont_take_the_next(NotSent::Stopped),
            "doubt" => self.agent_wont_take_the_next(NotSent::Unsure),
            "quit" => {
                self.worker.stop().await;
                self.agent_is_gone();
                self.worker = Self::start(&self.database, &self.fake, &self.prepare);
            }
            "queue" => script().steers_at_once = false,
            _ => panic!("there's no step called {step}"),
        }
    }

    fn check(&self, has_to_have_all: bool) -> std::result::Result<(), String> {
        let since = self.fake.0.lock().unwrap().session_began_at;
        let (said, heard) = (&self.said, &self.fake.heard()[since..]);
        let (mut read, mut turn) = (vec![], vec![]);
        for told in heard {
            let warns = told.contains("You may already have had");
            let is_new_turn = told.starts_with("send");
            let turn_before = is_new_turn.then(|| std::mem::take(&mut turn));
            let turn_before = turn_before.filter(|_| warns).unwrap_or_default();
            let words = told.split([' ', '+']);
            for word in words.filter(|word| said.iter().any(|it| it == word)) {
                if !read.contains(&word) {
                    read.push(word);
                } else if !turn_before.contains(&word) {
                    return Err(format!("{word} came again without a word: {heard:#?}"));
                }
                turn.push(word);
            }
        }
        if !said.iter().zip(&read).all(|(said, read)| said == read) {
            return Err(format!(
                "{read:?} is out of order, or lacks one: {heard:#?}"
            ));
        }
        if has_to_have_all && read.len() < said.len() {
            return Err(format!(
                "{said:?} was sent, but only {read:?} came: {heard:#?}"
            ));
        }
        Ok(())
    }

    async fn play(steps: &[&str]) -> std::result::Result<(), String> {
        let mut history = Self::new();
        for (at, step) in steps.iter().chain(&ENDING).enumerate() {
            let ran = history.runs();
            let taken = timeout(ONCE_NOTHING_ELSE_HAPPENS, history.take(step)).await;
            taken.map_err(|_| format!("{step} got no answer"))?;
            let rests = timeout(ONCE_NOTHING_ELSE_HAPPENS, history.worker.settled()).await;
            let script = history.fake.0.lock().unwrap();
            let hangs = script.starts_after.is_some();
            let listens = !hangs && !matches!(script.wont_listen, Some(NotSent::Refused(_)));
            let hears = match *step {
                "send" => !ran || script.steers_at_once,
                "finish" | "step" => ran,
                _ => false,
            };
            drop(script);
            if rests.is_err() && !hangs {
                return Err(format!("it never rests after {step}"));
            }
            let is_over = at + 1 == steps.len() + ENDING.len();
            history.check(is_over || listens && hears)?;
        }
        Ok(())
    }
}

async fn shortest(mut steps: Vec<&str>, mut why: String) -> (Vec<&str>, String) {
    let mut at = 0;
    while at < steps.len() {
        let mut fewer = steps.clone();
        fewer.remove(at);
        match History::play(&fewer).await {
            Err(still) => (steps, why, at) = (fewer, still, 0),
            Ok(()) => at += 1,
        }
    }
    (steps, why)
}

#[tokio::test(start_paused = true)]
async fn no_history_loses_repeats_or_reorders_a_message() {
    let asked = std::env::var("HISTORIES").unwrap_or_else(|_| AT_COMMIT.to_string());
    let Ok(count) = asked.parse() else {
        let steps: Vec<_> = asked.split_whitespace().collect();
        return History::play(&steps)
            .await
            .unwrap_or_else(|why| panic!("{why}"));
    };
    for seed in 1..=count {
        let mut dice = StdRng::seed_from_u64(seed);
        let known: Vec<_> = STEPS.split(", ").collect();
        let steps = (0..LENGTH).map(|_| *known.choose(&mut dice).unwrap());
        let all = steps.collect::<Vec<_>>().join(" ");
        println!("seed {seed}: HISTORIES=\"{all}\" {AGAIN}");
        let steps: Vec<_> = all.split(' ').collect();
        if let Err(why) = History::play(&steps).await {
            let (steps, why) = shortest(steps, why).await;
            let steps = steps.join(" ");
            panic!("seed {seed}, {all}\n{why}\nThe shortest: HISTORIES=\"{steps}\" {AGAIN}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn what_is_still_open_still_fails() {
    for (issue, step, steps, why) in STILL_OPEN {
        let steps: Vec<_> = steps.split(' ').collect();
        let played = History::play(&steps).await;
        assert!(
            matches!(&played, Err(error) if error.starts_with(why)),
            "{issue} is fixed, or fails in another way: {played:?}. Once it's fixed, move \"{step}\" from STILL_OPEN to STEPS"
        );
    }
}
