use super::*;
use crate::link::says::Says;
use meh_link::api::{
    endpoint::Endpoint as _,
    threads::{RemoveMessage, SendMessage},
};
use meh_testing::alike;
use proptest::{
    collection::vec,
    prelude::*,
    sample::{Index as Which, select},
};
use serde_json::{Value, from_value};
use std::sync::{Arc, Mutex};
use tokio::runtime::{Builder, Runtime};

const MOST_ROUNDS: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fate {
    Comes,
    LosesItsReply,
    IsLost,
    IsRefused,
    IsReadAtOnce,
}

#[derive(Clone, Debug)]
enum Step {
    Says,
    Rewords(Which),
    Removes(Which),
    BeginsToEdit(Which),
    LeavesTheEdit(Which),
    SendsNow(Which),
    Goes,
    Meets(Which, [Fate; 2]),
    TheAgentReads,
    ShowsWhatCame,
    TimePasses,
    Quits,
}

fn step() -> impl Strategy<Value = Step> {
    let fate = select(vec![
        Fate::Comes,
        Fate::Comes,
        Fate::LosesItsReply,
        Fate::IsLost,
        Fate::IsRefused,
        Fate::IsReadAtOnce,
    ]);
    prop_oneof![
        4 => Just(Step::Says),
        3 => any::<Which>().prop_map(Step::Rewords),
        2 => any::<Which>().prop_map(Step::Removes),
        1 => any::<Which>().prop_map(Step::BeginsToEdit),
        1 => any::<Which>().prop_map(Step::LeavesTheEdit),
        1 => any::<Which>().prop_map(Step::SendsNow),
        6 => Just(Step::Goes),
        8 => (any::<Which>(), [fate.clone(), fate]).prop_map(|(which, fates)| Step::Meets(which, fates)),
        1 => Just(Step::TheAgentReads),
        1 => Just(Step::ShowsWhatCame),
        3 => Just(Step::TimePasses),
        2 => Just(Step::Quits),
    ]
}

#[derive(Debug)]
struct Got {
    id: MessageId,
    words: String,
    is_read: bool,
}

#[derive(Debug, Default)]
struct Gateway {
    got: Vec<Got>,
    removed: BTreeSet<MessageId>,
}

fn words(content: &[Block]) -> String {
    let text = content.iter().find_map(|block| match block {
        Block::Text { text } => Some(text.clone()),
        _ => None,
    });
    text.unwrap()
}

fn no(code: ErrorCode) -> Result<Value, ClientError> {
    Err(ClientError::Refused {
        code,
        message: "no".into(),
    })
}

impl Gateway {
    fn meets(&mut self, name: &str, body: Value, fate: Fate) -> Result<Value, ClientError> {
        if fate == Fate::IsLost {
            return Err(ClientError::Lost);
        }
        let answer = self.hears(name, body, fate == Fate::IsRefused)?;
        if fate == Fate::IsReadAtOnce {
            self.is_read();
        }
        match fate {
            Fate::LosesItsReply => Err(ClientError::Lost),
            _ => Ok(answer),
        }
    }

    fn is_read(&mut self) {
        for got in &mut self.got {
            got.is_read = true;
        }
    }

    fn hears(&mut self, name: &str, body: Value, may_refuse: bool) -> Result<Value, ClientError> {
        let its = |id| move |got: &&mut Got| got.id == id;
        match name {
            SendMessage::NAME => {
                let SendMessage { id, content, .. } = from_value(body).unwrap();
                let is_known = self.got.iter().any(|got| got.id == id);
                if is_known || self.removed.contains(&id) {
                    return Ok(Value::Null);
                }
                if may_refuse {
                    return no(ErrorCode::Archived);
                }
                self.got.push(Got {
                    id,
                    words: words(&content),
                    is_read: false,
                });
            }
            EditMessage::NAME => {
                let edit: EditMessage = from_value(body).unwrap();
                match self.got.iter_mut().find(its(edit.message)) {
                    None => return no(ErrorCode::NoMessage),
                    Some(got) if got.is_read => return no(ErrorCode::Taken),
                    Some(got) => got.words = words(&edit.content),
                }
            }
            RemoveMessage::NAME => {
                let RemoveMessage { message, .. } = from_value(body).unwrap();
                if self.got.iter().any(|got| got.id == message && got.is_read) {
                    return no(ErrorCode::Taken);
                }
                self.got.retain(|got| got.id != message);
                self.removed.insert(message);
            }
            other => panic!("the outbox asked for {other}"),
        }
        Ok(Value::Null)
    }
}

#[derive(Debug)]
struct Mine {
    id: MessageId,
    words: String,
    is_removed: bool,
    keeps_its_place: bool,
}

struct Story {
    trial: Trial,
    thread: ThreadId,
    now_ms: u64,
    mine: Vec<Mine>,
    going: Vec<Errand>,
    gateway: Arc<Mutex<Gateway>>,
    runtime: Runtime,
    couldnt_change: BTreeSet<MessageId>,
}

impl Story {
    fn new() -> Self {
        let mut trial = Trial::new();
        let thread = trial.thread();
        Self {
            trial,
            thread,
            now_ms: WRITTEN,
            mine: vec![],
            going: vec![],
            gateway: Arc::default(),
            runtime: Builder::new_current_thread().build().unwrap(),
            couldnt_change: BTreeSet::new(),
        }
    }

    fn one(&mut self, which: Which) -> Option<&mut Mine> {
        let outbox = &self.trial.outbox;
        let here = self.mine.iter_mut().filter(|its| outbox.holds(its.id));
        let mut here: Vec<_> = here.collect();
        (!here.is_empty()).then(|| here.swap_remove(which.index(here.len())))
    }

    fn goes(&mut self) {
        let errands = self.trial.next(self.now_ms);
        self.going.extend(errands);
    }

    fn meets(&mut self, at: usize, fates: [Fate; 2]) {
        let errand = self.going.remove(at);
        let (id, gateway) = (errand.id, self.gateway.clone());
        let mut fates = fates.into_iter();
        let says = Says::with(move |name, body| {
            let fate = fates.next().unwrap();
            gateway.lock().unwrap().meets(name, body, fate)
        });
        let outcome = self
            .runtime
            .block_on(async { errand.run(says.link()).await });
        if matches!(outcome, Outcome::NotSent(_)) {
            for its in &mut self.mine {
                its.keeps_its_place &= !self.trial.outbox.holds(its.id);
            }
        }
        let notice = self.trial.outbox.went(id, outcome, self.now_ms);
        if let Some(Notice::NotChanged(..)) = notice {
            self.couldnt_change.insert(id);
        }
    }

    fn takes(&mut self, step: Step) {
        self.now_ms += 10;
        let now_ms = self.now_ms;
        match step {
            Step::Says => {
                let words = format!("{} as written", self.mine.len());
                let id = self.trial.say_at(now_ms, self.thread, &words);
                self.mine.push(Mine {
                    id,
                    words,
                    is_removed: false,
                    keeps_its_place: true,
                });
            }
            Step::Rewords(which) => {
                let Some(its) = self.one(which) else { return };
                its.words = format!("{} at {now_ms}", its.words);
                let (id, words) = (its.id, its.words.clone());
                let Trial { outbox, bench, .. } = &mut self.trial;
                if outbox.is_held(id) {
                    outbox.send_now(id, &bench.index, now_ms);
                }
                outbox.reword(id, &words, Some(edit()), now_ms);
            }
            Step::Removes(which) => {
                let Some(its) = self.one(which) else { return };
                its.is_removed = true;
                let id = its.id;
                self.trial.outbox.remove(id, now_ms);
            }
            Step::BeginsToEdit(which) => {
                let Some(its) = self.one(which) else { return };
                its.keeps_its_place = false;
                let id = its.id;
                self.trial.outbox.begin_edit(id, edit());
            }
            Step::LeavesTheEdit(which) => {
                let Some(id) = self.one(which).map(|its| its.id) else {
                    return;
                };
                self.trial.outbox.leave_edit(id, edit());
            }
            Step::SendsNow(which) => {
                let Some(id) = self.one(which).map(|its| its.id) else {
                    return;
                };
                let Trial { outbox, bench, .. } = &mut self.trial;
                outbox.send_now(id, &bench.index, now_ms);
            }
            Step::Goes => self.goes(),
            Step::Meets(which, fates) => {
                if !self.going.is_empty() {
                    self.meets(which.index(self.going.len()), fates);
                }
            }
            Step::TheAgentReads => self.gateway.lock().unwrap().is_read(),
            Step::ShowsWhatCame => {
                for got in &self.gateway.lock().unwrap().got {
                    self.trial.outbox.has_arrived(got.id, now_ms);
                }
            }
            Step::TimePasses => self.now_ms += MINUTE,
            Step::Quits => {
                self.going.clear();
                self.trial.reopen();
            }
        }
    }

    fn ends(&mut self) {
        for _ in 0..MOST_ROUNDS {
            self.now_ms += MINUTE;
            let all = self.trial.outbox.all.iter();
            let stay = all.filter(|its| its.not_sent.is_some() || its.is_held());
            for id in stay.map(|its| its.id).collect::<Vec<_>>() {
                let Trial { outbox, bench, .. } = &mut self.trial;
                outbox.send_now(id, &bench.index, self.now_ms);
            }
            self.goes();
            if self.trial.outbox.all.is_empty() && self.going.is_empty() {
                return;
            }
            for _ in 0..self.going.len() {
                self.meets(0, [Fate::Comes; 2]);
            }
        }
        panic!("it never settles: {:#?}", self.trial.outbox.all);
    }

    fn check(&self) {
        let (gateway, mine) = (self.gateway.lock().unwrap(), &self.mine);
        let got = &gateway.got;
        let says = || format!("mine: {mine:#?}\ngot: {got:#?}");
        assert_eq!(self.trial.files(), [""; 0]);
        for its in mine {
            let there: Vec<_> = got.iter().filter(|got| got.id == its.id).collect();
            match there[..] {
                [] => assert!(its.is_removed, "{its:?} was lost\n{}", says()),
                [there] if its.is_removed => {
                    assert!(there.is_read, "{its:?} is still there\n{}", says());
                }
                [there] => {
                    let was_told = there.is_read && self.couldnt_change.contains(&its.id);
                    let is_right = there.words == its.words || was_told;
                    assert!(is_right, "{its:?} has older words\n{}", says());
                }
                _ => panic!("{its:?} came twice\n{}", says()),
            }
        }
        let in_line = mine
            .iter()
            .filter(|its| its.keeps_its_place && !its.is_removed);
        let in_line: Vec<_> = in_line.map(|its| its.id).collect();
        let came = got.iter().map(|got| got.id);
        let came: Vec<_> = came.filter(|id| in_line.contains(id)).collect();
        let wanted = in_line.into_iter().filter(|id| came.contains(id));
        assert_eq!(wanted.collect::<Vec<_>>(), came, "{}", says());
    }
}

proptest! {
    #![proptest_config(alike(400))]

    #[test]
    fn no_story_loses_repeats_or_reorders_what_you_write(steps in vec(step(), 1..60)) {
        let mut story = Story::new();
        for step in steps {
            story.takes(step);
        }
        story.ends();
        story.check();
    }
}
