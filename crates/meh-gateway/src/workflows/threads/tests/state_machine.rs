use super::{super::send_paused, delivering::Queue, *};
use meh_link::api::{HeldMessage, NotSent, threads::SendPaused};
use meh_testing::{comes_to_rest, proptest_config};
use proptest::{
    collection::vec,
    prelude::*,
    sample::{Index as Which, select},
};
use std::collections::BTreeSet;

const MOST_ROUNDS: usize = 60;
const SEQ: u64 = 5;
const FIRST: u64 = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fate {
    Comes,
    LosesItsReply,
    IsLost,
}

#[derive(Clone, Debug)]
enum Step {
    Writes,
    Rewords(Which),
    Removes(Which),
    TheDeviceHears(Fate),
    TheAgentReads,
    TheDeviceIsOff,
    TheDeviceIsBack,
    TheGatewayRestarts,
}

fn step() -> impl Strategy<Value = Step> {
    let fate = select(vec![
        Fate::Comes,
        Fate::Comes,
        Fate::Comes,
        Fate::LosesItsReply,
        Fate::IsLost,
    ]);
    prop_oneof![
        4 => Just(Step::Writes),
        3 => any::<Which>().prop_map(Step::Rewords),
        2 => any::<Which>().prop_map(Step::Removes),
        6 => fate.prop_map(Step::TheDeviceHears),
        1 => Just(Step::TheAgentReads),
        2 => Just(Step::TheDeviceIsOff),
        3 => Just(Step::TheDeviceIsBack),
        1 => Just(Step::TheGatewayRestarts),
    ]
}

#[derive(Debug)]
struct Got {
    id: MessageId,
    words: String,
    is_read: bool,
}

#[derive(Debug, Default)]
struct Device {
    got: Vec<Got>,
    removed: BTreeSet<MessageId>,
}

fn words(content: &[Block]) -> String {
    match content {
        [Block::Text { text }] => text.clone(),
        other => panic!("{other:?}"),
    }
}

impl Device {
    fn hears(&mut self, command: ThreadCommand) -> std::result::Result<(), RpcErrorKind> {
        match command {
            ThreadCommand::Send { id, content, .. } => {
                let id = id.unwrap();
                let is_known = self.got.iter().any(|got| got.id == id);
                if !is_known && !self.removed.contains(&id) {
                    self.got.push(Got {
                        id,
                        words: words(&content),
                        is_read: false,
                    });
                }
            }
            ThreadCommand::Edit {
                message, content, ..
            } => match self.got.iter_mut().find(|got| got.id == message) {
                None => return Err(RpcErrorKind::NoMessage),
                Some(got) if got.is_read => return Err(RpcErrorKind::Taken),
                Some(got) => got.words = words(&content),
            },
            ThreadCommand::Remove { message } => {
                let is_it = |got: &Got| got.id == message;
                if self.got.iter().any(|got| is_it(got) && got.is_read) {
                    return Err(RpcErrorKind::Taken);
                }
                self.got.retain(|got| !is_it(got));
                self.removed.insert(message);
            }
            other => panic!("the gateway sent {other:?}"),
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Does {
    Writes,
    Rewords(String),
    Removes,
}

#[derive(Debug)]
struct Mine {
    id: MessageId,
    may_say: BTreeSet<String>,
    is_written: bool,
    was_removed: Option<bool>,
    was_too_late: bool,
    follows: Vec<MessageId>,
}

struct Doing {
    at: usize,
    does: Does,
    ends: JoinHandle<Result<()>>,
}

struct Story {
    queue: Queue,
    device: Device,
    mine: Vec<Mine>,
    doing: Vec<Doing>,
    is_linked: bool,
}

impl Story {
    fn new() -> Self {
        let queue = Queue::before_any_thread();
        queue.is_at(SEQ);
        Self {
            queue,
            device: Device::default(),
            mine: vec![],
            doing: vec![],
            is_linked: true,
        }
    }

    fn begins(&mut self, at: usize, does: Does) {
        let home = &self.queue.home;
        let (gateway, caller) = (home.gateway.clone(), home.someone());
        let (thread, id) = (home.start.id, self.mine[at].id);
        let ends = match does.clone() {
            Does::Writes => {
                let first = self.mine[at].may_say.first().unwrap();
                let asked = SendMessage {
                    thread,
                    id,
                    content: vec![Block::text(first)],
                    seen: None,
                    reply_to: None,
                };
                tokio::spawn(send_message(gateway, caller, asked))
            }
            Does::Rewords(words) => {
                let asked = EditMessage {
                    thread,
                    message: id,
                    content: vec![Block::text(&words)],
                    edit: None,
                };
                tokio::spawn(edit_message(gateway, caller, asked))
            }
            Does::Removes => {
                let asked = RemoveMessage {
                    thread,
                    message: id,
                };
                tokio::spawn(remove_message(gateway, caller, asked))
            }
        };
        self.doing.push(Doing { at, does, ends });
    }

    fn one(&self, which: Which) -> Option<usize> {
        let is_free = |at: &usize| {
            let its = &self.mine[*at];
            let is_busy = self.doing.iter().any(|doing| doing.at == *at);
            its.is_written && its.was_removed.is_none() && !is_busy
        };
        let free: Vec<_> = (0..self.mine.len()).filter(is_free).collect();
        (!free.is_empty()).then(|| free[which.index(free.len())])
    }

    async fn notes_what_ended(&mut self) {
        comes_to_rest().await;
        let doing = std::mem::take(&mut self.doing);
        let (ended, goes_on) = doing.into_iter().partition(|it| it.ends.is_finished());
        self.doing = goes_on;
        for Doing { at, does, ends } in ended {
            let went = ends.await.unwrap();
            self.went(at, does, Some(went));
        }
    }

    fn follows_a_replacement(&mut self, at: usize, reworded: &str) {
        let is_new = |its: &HeldMessage| {
            words(&its.content) == reworded && self.mine.iter().all(|mine| mine.id != its.id)
        };
        let Some(replacement) = self.queue.held().into_iter().find(is_new) else {
            return;
        };
        let replaced = &mut self.mine[at];
        replaced.was_too_late = true;
        let follows = [&replaced.follows[..], &[replaced.id]].concat();
        self.mine.push(Mine {
            id: replacement.id,
            may_say: [reworded.to_owned()].into(),
            is_written: true,
            was_removed: None,
            was_too_late: false,
            follows,
        });
    }

    fn went(&mut self, at: usize, does: Does, went: Option<Result<()>>) {
        if let Does::Rewords(words) = &does {
            self.follows_a_replacement(at, words);
        }
        let was_taken = matches!(
            &went,
            Some(Err(GatewayError::Worker(why))) if why.kind == RpcErrorKind::Taken
        );
        let its = &mut self.mine[at];
        match (does, went) {
            (Does::Writes, went) => its.is_written = matches!(went, Some(Ok(()))),
            (Does::Rewords(words), Some(Ok(()))) => its.may_say = [words].into(),
            (Does::Removes, Some(Ok(()))) => its.was_removed = Some(true),
            (Does::Rewords(words), _) => drop(its.may_say.insert(words)),
            _ if was_taken => {}
            (Does::Removes, _) => its.was_removed = Some(false),
        }
    }

    fn is_off(&mut self) {
        if std::mem::take(&mut self.is_linked) {
            self.queue.home.is_off();
        }
    }

    fn is_back(&mut self) {
        if !std::mem::replace(&mut self.is_linked, true) {
            self.queue.comes_back_at(SEQ);
        }
    }

    async fn hears(&mut self, fate: Fate) -> bool {
        let near = &mut self.queue.home.near;
        let mut orders = std::iter::from_fn(|| near.orders.try_recv().ok());
        let next = orders.find_map(|order| match order.what {
            GatewayRequest::Thread(gateway_rpc::Thread {
                command: ThreadRequest::ThreadCommand(command),
                ..
            }) => Some((order.id, command)),
            _ => None,
        });
        let Some((order, command)) = next else {
            return false;
        };
        let said = (fate != Fate::IsLost).then(|| self.device.hears(command));
        match said.filter(|_| fate == Fate::Comes) {
            None => self.is_off(),
            Some(Ok(())) => self.queue.answers(order).await,
            Some(Err(kind)) => self.queue.refuses(order, kind).await,
        }
        true
    }

    async fn takes(&mut self, step: Step) {
        match step {
            Step::Writes => {
                let words = format!("{} as written", self.mine.len());
                let written = self.mine.iter().filter(|its| its.is_written);
                self.mine.push(Mine {
                    id: delivering::id(FIRST + self.mine.len() as u64),
                    may_say: [words].into(),
                    is_written: false,
                    was_removed: None,
                    was_too_late: false,
                    follows: written.map(|its| its.id).collect(),
                });
                self.begins(self.mine.len() - 1, Does::Writes);
            }
            Step::Rewords(which) => {
                if let Some(at) = self.one(which) {
                    let last = self.mine[at].may_say.last().unwrap();
                    let words = format!("{last}, better");
                    self.begins(at, Does::Rewords(words));
                }
            }
            Step::Removes(which) => {
                if let Some(at) = self.one(which) {
                    self.begins(at, Does::Removes);
                }
            }
            Step::TheDeviceHears(fate) if self.is_linked => drop(self.hears(fate).await),
            Step::TheDeviceHears(_) => {}
            Step::TheAgentReads => {
                for got in &mut self.device.got {
                    got.is_read = true;
                }
            }
            Step::TheDeviceIsOff => self.is_off(),
            Step::TheDeviceIsBack => self.is_back(),
            Step::TheGatewayRestarts => {
                for Doing { at, does, ends } in std::mem::take(&mut self.doing) {
                    ends.abort();
                    self.went(at, does, None);
                }
                self.queue.home.restarts();
                self.queue.is_at(SEQ);
                self.queue.home.works();
                self.is_linked = true;
            }
        }
        self.notes_what_ended().await;
    }

    async fn decides_about_what_wasnt_sent(&mut self) {
        for its in self.queue.held() {
            let mine = self.mine.iter().position(|mine| mine.id == its.id);
            let mine = mine.unwrap();
            let done = match its.why {
                None => continue,
                Some(NotSent::Taken) => {
                    self.mine[mine].was_too_late = true;
                    soon(self.queue.home.removes(its.id)).await.unwrap()
                }
                Some(_) => {
                    let home = &self.queue.home;
                    let asked = SendPaused {
                        thread: home.start.id,
                        message: its.id,
                    };
                    let by = self.queue.who(self.queue.laptop());
                    soon(send_paused(home.gateway.clone(), by, asked)).await
                }
            };
            done.unwrap();
        }
    }

    async fn ends(&mut self) {
        for _ in 0..MOST_ROUNDS {
            self.is_back();
            self.notes_what_ended().await;
            let is_to_write = |at: &usize| {
                let is_going = self.doing.iter().any(|doing| doing.at == *at);
                !self.mine[*at].is_written && !is_going
            };
            let again: Vec<_> = (0..self.mine.len()).filter(is_to_write).collect();
            for at in &again {
                self.begins(*at, Does::Writes);
            }
            self.decides_about_what_wasnt_sent().await;
            comes_to_rest().await;
            let did_hear = self.hears(Fate::Comes).await;
            let is_quiet = self.doing.is_empty() && self.queue.held().is_empty();
            if !did_hear && again.is_empty() && is_quiet {
                return;
            }
        }
        panic!(
            "it never settles: {:#?}\n{:#?}",
            self.queue.held(),
            self.mine
        );
    }

    fn check(&self) {
        let (got, mine) = (&self.device.got, &self.mine);
        let says = || format!("mine: {mine:#?}\ngot: {got:#?}");
        for its in mine {
            let there: Vec<_> = got.iter().filter(|got| got.id == its.id).collect();
            match (&there[..], its.was_removed) {
                ([], Some(_)) | ([_], Some(false)) => {}
                ([], None) => panic!("{its:?} was lost\n{}", says()),
                ([there], Some(true)) => {
                    assert!(there.is_read, "{its:?} is still there\n{}", says());
                }
                ([there], None) => {
                    let is_right = its.was_too_late || its.may_say.contains(&there.words);
                    assert!(is_right, "{its:?} has other words\n{}", says());
                }
                _ => panic!("{its:?} came twice\n{}", says()),
            }
            let place = |id| got.iter().position(|got| got.id == id);
            let Some(at) = place(its.id) else { continue };
            for before in its.follows.iter().filter_map(|id| place(*id)) {
                assert!(before < at, "{its:?} came too early\n{}", says());
            }
        }
    }
}

proptest! {
    #![proptest_config(proptest_config(8))]

    #[test]
    fn no_story_loses_repeats_or_reorders_what_waits_for_a_device(steps in vec(step(), 1..30)) {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().build().unwrap();
        runtime.block_on(async {
            let mut story = Story::new();
            for step in steps {
                story.takes(step).await;
            }
            story.ends().await;
            story.check();
        });
    }
}
