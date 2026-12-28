use super::histories::History;
use super::*;
use crate::store::StoreError;
use rand::{RngExt, SeedableRng, rngs::StdRng, seq::IndexedRandom};
use std::collections::BTreeSet;

const LENGTH: usize = 14;
const STEPS: &str = "send, send, send, hear, hear, edit, edit, remove, move, move, ask, \
                     ask natively, answer, answer, check, note, wait, wait, end, end, app, app, \
                     finish, finish, finish, step, step, stop, stop, refuse, recover, die, crash, \
                     quit, archive, queue, lose, leave, begin, begin, limit, linger stop, linger stop, \
                     finish vanish send, finish doubt send, late, late, eager, eager, mute, \
                     compact, compact, gasp, swallow";
const ENDING: [&str; 6] = ["recover", "answer", "end", "send", "finish", "finish"];
const AGAIN: &str = "cargo nextest run --locked --workspace -E 'test(no_story_)'";
const MOST_TURNS_IT_TAKES: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    ForAPerson { is_saved: bool },
    ForAnyone,
}

impl Holds {
    fn outlasts_mehd(self) -> bool {
        self != Self::ForAPerson { is_saved: false }
    }
}

#[derive(Clone, Debug)]
struct Message {
    word: String,
    id: MessageId,
    is_from_a_person: bool,
}

#[derive(Clone, Default, Debug)]
struct Told {
    messages: Vec<Message>,
    others: Vec<String>,
    answers: Vec<String>,
    app: Option<String>,
    apps_before: BTreeSet<String>,
    only_an_old_session_heard: BTreeSet<String>,
    waits: Vec<Wait>,
    ended: Vec<Wait>,
    kept_in_mind: BTreeSet<String>,
    holds: Option<Holds>,
    began_by_itself: bool,
}

struct Taken {
    began: usize,
    done: usize,
    after: Told,
    what: String,
}

struct Stop {
    folder: PathBuf,
    agent: Agents,
}

#[derive(Clone, Default)]
struct Agents {
    heard: Vec<String>,
    sessions: BTreeMap<String, Session>,
    session: String,
    sessions_made: usize,
    just_read: Vec<Read>,
    gone: Vec<String>,
    couldnt_say: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ItsSession {
    HasIt,
    NeverSavedIt,
    WasNeverMade,
    CantSay,
}

impl Agents {
    fn of(script: &Script) -> Self {
        Self {
            heard: script.heard.clone(),
            sessions: script.sessions.clone(),
            session: script.session.clone(),
            sessions_made: script.sessions_made,
            just_read: script.just_read.clone(),
            gone: script.gone.clone(),
            couldnt_say: script.couldnt_say,
        }
    }

    fn may_have(&self) -> Vec<ItsSession> {
        let mut may = vec![ItsSession::HasIt, ItsSession::CantSay];
        if let Some(read) = self.just_read.first() {
            may.push(ItsSession::NeverSavedIt);
            let has_no_more = self.sessions[&read.session].saved.len() == self.just_read.len();
            may.extend(has_no_more.then_some(ItsSession::WasNeverMade));
        }
        may
    }

    fn come_back(&self, its_session: ItsSession) -> Fake {
        let fake = Fake::default();
        let mut script = fake.0.lock().unwrap();
        let its = self.clone();
        (script.heard, script.gone, script.just_read) = (its.heard, its.gone, its.just_read);
        (script.sessions, script.session) = (its.sessions, its.session);
        script.sessions_made = its.sessions_made;
        script.couldnt_say = its.couldnt_say;
        (script.steerable, script.steers_at_once) = (true, true);
        script.cant_say = its_session == ItsSession::CantSay;
        drop(script);
        if matches!(
            its_session,
            ItsSession::NeverSavedIt | ItsSession::WasNeverMade
        ) {
            fake.never_saved_what_it_just_read();
        }
        if its_session == ItsSession::WasNeverMade {
            fake.0.lock().unwrap().sessions.remove(&self.session);
        }
        fake
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Full,
    Locked,
}

#[derive(Default)]
struct Faults {
    writes: usize,
    refused: usize,
    first: usize,
    last: usize,
    kind: Option<Fault>,
}

impl Faults {
    fn next(&mut self) -> Option<StoreError> {
        self.writes += 1;
        let kind = self.kind?;
        let is_on = (self.first..=self.last).contains(&self.writes);
        self.refused += usize::from(is_on);
        is_on.then(|| match kind {
            Fault::Full => StoreError::Full,
            Fault::Locked => is_locked(),
        })
    }
}

struct Story {
    history: History,
    told: Told,
    taken: Vec<Taken>,
    stops: Arc<Mutex<Vec<Stop>>>,
    faults: Arc<Mutex<Faults>>,
    dice: StdRng,
    words: usize,
    heard_when_held: usize,
    _folder: meh_testing::TestDir,
}

type Checked = std::result::Result<(), String>;

fn is_a_word(token: &str) -> bool {
    let digits = token.strip_suffix('z').and_then(|token| token.get(1..));
    digits.is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
}

fn words(told: &str) -> impl Iterator<Item = &str> {
    told.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| is_a_word(token))
}

fn carries_on(told: &str) -> bool {
    let is_a_new_session = told.contains("You worked on this thread before");
    let past = told.split_once("</meh-note>").filter(|_| is_a_new_session);
    let new = past.map_or(told, |(_, new)| new);
    new.contains("arry on") && words(new).next().is_none()
}

fn may_repeat(told: &str) -> bool {
    told.contains("You may already have")
}

impl Told {
    fn lets_start<'a>(&self, mut turns: impl Iterator<Item = &'a String>) -> bool {
        self.holds.is_none() || turns.all(|told| self.began_by_itself && carries_on(told))
    }

    fn knows(&self, word: &str) -> bool {
        let mut messages = self.messages.iter().map(|message| &message.word);
        messages.any(|it| it == word)
            || self.others.iter().any(|it| it == word)
            || self.answers.iter().any(|it| it == word)
            || self.app.as_deref() == Some(word)
            || self.apps_before.contains(word)
            || self.kept_in_mind.contains(word)
            || self.only_an_old_session_heard.contains(word)
    }

    fn forget_what_isnt_in_the_past(&mut self, heard: &[String]) {
        let is_heard = |word: &str| heard.iter().any(|told| words(told).any(|it| it == word));
        let told = self.others.iter().chain(&self.kept_in_mind);
        let told = told.chain(&self.app);
        let told: Vec<_> = told.filter(|word| is_heard(word)).cloned().collect();
        self.only_an_old_session_heard.extend(told);
    }

    fn check(&self, fake: &Fake, is_over: bool) -> Checked {
        let heard = fake.its_session_has();
        let its = self.check_what_it_has(&heard, fake.couldnt_say(), is_over);
        its.map_err(|why| format!("{why}: {heard:#?}"))
    }

    fn check_what_it_has(&self, heard: &[String], may_warn: bool, is_over: bool) -> Checked {
        let mut read: Vec<&str> = vec![];
        let at_once = heard.iter().filter(|told| told.starts_with("answer "));
        let at_once: Vec<_> = at_once.flat_map(|told| words(told)).collect();
        for told in heard {
            if may_repeat(told) && !may_warn {
                return Err("its session could say, but it heard a warning".into());
            }
            let mut its: Vec<_> = words(told).collect();
            its.dedup();
            its.sort_by_key(|word| self.others.iter().position(|it| it == word));
            for word in its {
                if !self.knows(word) {
                    return Err(format!("{word} was taken back, or never said"));
                }
                if !read.contains(&word) {
                    read.push(word);
                } else if !may_repeat(told) {
                    return Err(format!("{word} came again without a word"));
                }
            }
        }
        let messages = self.messages.iter().map(|message| message.word.as_str());
        let lists: [(&str, Vec<&str>); 3] = [
            ("messages", messages.collect()),
            ("others", self.others.iter().map(String::as_str).collect()),
            ("answers", self.answers.iter().map(String::as_str).collect()),
        ];
        for (what, said) in lists {
            let may_lack = |word: &&str| {
                self.only_an_old_session_heard.contains(*word) || self.kept_in_mind.contains(*word)
            };
            let is_at_once = |word: &str| what == "answers" && at_once.contains(&word);
            let its = read.iter().filter(|word| said.contains(word)).copied();
            let its: Vec<_> = its.filter(|word| !may_lack(word)).collect();
            let said: Vec<_> = said.into_iter().filter(|word| !may_lack(word)).collect();
            let in_line = |word: &&&str| !is_at_once(word);
            let said_in_line: Vec<_> = said.iter().filter(in_line).collect();
            let read_in_line: Vec<_> = its.iter().filter(in_line).collect();
            if !said_in_line.starts_with(&read_in_line) {
                return Err(format!("of the {what} {said:?} it read {its:?}"));
            }
            if is_over && its.len() < said.len() {
                return Err(format!("of the {what} {said:?} only {its:?} came"));
            }
        }
        let kept = self.kept_in_mind.iter().filter(|word| {
            self.others.contains(word) && !self.only_an_old_session_heard.contains(*word)
        });
        for word in kept {
            if is_over && !read.contains(&word.as_str()) {
                return Err(format!("{word} never came"));
            }
        }
        let app = self
            .app
            .as_deref()
            .filter(|app| !read.contains(app) && !self.only_an_old_session_heard.contains(*app));
        match app {
            Some(app) if is_over => Err(format!("{app} never came")),
            _ => Ok(()),
        }
    }
}

impl Story {
    fn new(seed: u64, fault: Option<(Fault, usize, usize)>) -> Self {
        let thread = ThreadId::made_at(1);
        let holds_all = meh_testing::TestDir::new();
        let dir = holds_all.to_path_buf();
        let database = dir.join("threads.db");
        let (kind, first, length) = match fault {
            Some((kind, first, length)) => (Some(kind), first, length),
            None => (None, 0, 0),
        };
        let faults = Arc::new(Mutex::new(Faults {
            writes: 0,
            refused: 0,
            first,
            last: first + length,
            kind,
        }));
        let stops: Arc<Mutex<Vec<Stop>>> = Arc::default();
        let fake: Arc<Mutex<Option<Fake>>> = Arc::default();
        let prepare = {
            let (dir, stops, faults, fake) =
                (dir.clone(), stops.clone(), faults.clone(), fake.clone());
            move |store: &mut Store| {
                let (dir, stops, fake) = (dir.clone(), stops.clone(), fake.clone());
                store.after_each_commit(move || {
                    let fake = fake.lock().unwrap();
                    let script = fake.as_ref().map(|fake| fake.0.lock().unwrap());
                    let agent = script.map(|script| Agents::of(&script));
                    let mut stops = stops.lock().unwrap();
                    let folder = dir.join(stops.len().to_string());
                    std::fs::create_dir_all(&folder).unwrap();
                    for file in ["threads.db", "threads.db-wal"] {
                        let _ = std::fs::copy(dir.join(file), folder.join(file));
                    }
                    let agent = agent.unwrap_or_default();
                    stops.push(Stop { folder, agent });
                });
                let faults = faults.clone();
                store.breaks_when(Box::new(move || faults.lock().unwrap().next()));
            }
        };
        let history = History::kept_in(thread, database, Arc::new(prepare));
        *fake.lock().unwrap() = Some(history.fake.clone());
        Self {
            _folder: holds_all,
            history,
            told: Told::default(),
            taken: vec![],
            stops,
            faults,
            dice: StdRng::seed_from_u64(seed),
            words: 0,
            heard_when_held: 0,
        }
    }

    fn word(&mut self, of: char) -> String {
        self.words += 1;
        format!("{of}{}z", self.words)
    }

    fn commits(&self) -> usize {
        self.stops.lock().unwrap().len()
    }

    fn may_run(&self) -> bool {
        self.history.runs() || self.told.began_by_itself
    }

    fn has_heard(&self, word: &str) -> bool {
        let heard = self.history.fake.its_session_has();
        heard.iter().any(|told| words(told).any(|it| it == word))
    }

    fn began_unheard_with(&self, word: &str) -> bool {
        let script = self.history.fake.0.lock().unwrap();
        let mut unread = script.unread.iter();
        let begins = |read: &Read| read.text.starts_with("send ");
        unread.any(|read| begins(read) && words(&read.text).any(|it| it == word))
    }

    fn may_be_in_a_lost_session(&mut self, word: &str) {
        let is_lost = {
            let script = self.history.fake.0.lock().unwrap();
            script.gone.contains(&script.session)
        };
        if is_lost && self.has_heard(word) {
            self.told.only_an_old_session_heard.insert(word.to_owned());
        }
    }

    async fn say(&mut self, is_from_a_person: bool) {
        let word = self.word(if is_from_a_person { 'm' } else { 'h' });
        let device = is_from_a_person.then(|| DeviceId::made_at(1));
        let (id, content) = (MessageId::made_at(now_ms()), vec![Block::text(&word)]);
        let (worker, thread) = (&self.history.worker, self.history.thread);
        let said = Said {
            id: Some(id),
            ..Said::new(content, device)
        };
        let sent = worker.hear(thread, said).await;
        if sent.is_ok() {
            self.told.messages.push(Message {
                word,
                id,
                is_from_a_person,
            });
            if is_from_a_person || self.told.holds == Some(Holds::ForAnyone) {
                self.told.holds = None;
            }
        }
    }

    async fn ask(&mut self, blocks: bool) {
        let summary = self.history.worker.summary(self.history.thread).unwrap();
        if summary.question.is_none() && self.history.runs() && self.history.has_agent() {
            self.history.fake.say(EventKind::Asked {
                id: QuestionId::made_at(now_ms()),
                question: "Which?".into(),
                choices: vec![],
                pick: None,
                blocks,
                offer: None,
            });
        }
    }

    async fn take(&mut self, step: &str) {
        let (worker, thread) = (self.history.worker.clone(), self.history.thread);
        let mut ends_it = match step {
            "finish" => self.history.runs() && self.history.has_agent(),
            "stop" => self.may_run() && self.history.has_agent(),
            _ => false,
        };
        match step {
            "send" => self.say(true).await,
            "hear" => self.say(false).await,
            "edit" => {
                let word = self.word('e');
                let Some(old) = self.told.messages.choose(&mut self.dice).cloned() else {
                    return;
                };
                let content = vec![Block::text(&word)];
                if worker.edit(thread, old.id, content, None).await.is_ok() {
                    self.may_be_in_a_lost_session(&old.word);
                    let mut its = self.told.messages.iter_mut();
                    its.find(|it| it.id == old.id).unwrap().word = word;
                }
            }
            "remove" => {
                let Some(old) = self.told.messages.choose(&mut self.dice).cloned() else {
                    return;
                };
                if worker.remove(thread, old.id).await.is_ok() {
                    self.may_be_in_a_lost_session(&old.word);
                    self.told.messages.retain(|it| it.id != old.id);
                }
            }
            "move" => {
                let of = |dice: &mut StdRng| self.told.messages.choose(dice).cloned();
                let (Some(old), Some(before)) = (of(&mut self.dice), of(&mut self.dice)) else {
                    return;
                };
                let before = self.dice.random_bool(0.7).then_some(before.id);
                let moved = worker.move_before(thread, old.id, before).await;
                if moved.is_ok() && before != Some(old.id) {
                    let messages = &mut self.told.messages;
                    messages.retain(|it| it.id != old.id);
                    let at = before.and_then(|id| messages.iter().position(|it| it.id == id));
                    messages.insert(at.unwrap_or(messages.len()), old);
                }
            }
            "ask" => self.ask(false).await,
            "ask natively" => self.ask(true).await,
            "answer" => {
                let word = self.word('a');
                let question = worker.summary(thread).unwrap().question;
                let Some(question) = question else { return };
                let device = DeviceId::made_at(1);
                self.history.fake.0.lock().unwrap().couldnt_say |= self.history.has_agent();
                let answered = worker.answer(thread, question, word.clone(), device, None);
                if answered.await.is_ok() {
                    self.told.answers.push(word);
                    self.told.holds = None;
                }
            }
            "check" | "note" => {
                let word = self.word('c');
                let told = match step {
                    "check" => worker.wake(thread, word.clone()).await,
                    _ => worker.note(thread, word.clone()).await,
                };
                if told.is_ok() {
                    self.told.others.push(word);
                }
            }
            "wait" => {
                let word = self.word('w');
                let mut wait = wait(word.trim_end_matches('z'));
                wait.what = threads(&[ThreadId::made_at(self.words as u64)]);
                if worker.wait(thread, wait.clone()).await.is_ok() {
                    self.told.waits.push(wait);
                }
            }
            "end" => {
                if !self.told.waits.is_empty() {
                    let mut wait = self.told.waits.remove(0);
                    wait.text.push('z');
                    self.told.ended.push(wait);
                }
                if self.told.ended.is_empty() {
                    return;
                }
                let told = worker.know(thread, over(&self.told.ended)).await;
                let words = self.told.ended.iter().map(|wait| wait.text.clone());
                match told {
                    Ok(()) => {
                        self.told.others.extend(words);
                        self.told.ended.clear();
                    }
                    Err(_) => self.told.kept_in_mind.extend(words),
                }
            }
            "app" => {
                let word = self.word('p');
                let set = worker.set_context(thread, "app".into(), "App".into(), word.clone());
                if set.await.is_ok() {
                    let before = self.told.app.replace(word);
                    self.told.apps_before.extend(before);
                }
            }
            "stop" => {
                let starts_the_rest = self.may_run() && {
                    let messages = self.told.messages.iter();
                    let from_a_person = messages.filter(|it| it.is_from_a_person);
                    let mut said = from_a_person.map(|it| &it.word).chain(&self.told.answers);
                    said.any(|word| !self.has_heard(word) && !self.began_unheard_with(word))
                };
                let refused = self.faults.lock().unwrap().refused;
                let stopped = worker.stop_turn(thread).await;
                ends_it &= stopped.is_ok();
                worker.settled().await;
                if stopped.is_ok() && !starts_the_rest {
                    let is_saved = self.faults.lock().unwrap().refused == refused;
                    self.told.holds = Some(Holds::ForAPerson { is_saved });
                }
            }
            "archive" => {
                ends_it = worker.archive(thread, Archived::ByHand).await.is_ok();
                if ends_it {
                    self.told.waits.clear();
                    self.told.ended.clear();
                    self.told.holds.get_or_insert(Holds::ForAnyone);
                }
            }
            "lose" => {
                self.told
                    .forget_what_isnt_in_the_past(&self.history.fake.heard());
                {
                    let mut script = self.history.fake.0.lock().unwrap();
                    let session = script.session.clone();
                    script.gone.push(session);
                }
                self.history.take("die").await;
            }
            "linger" => self.history.fake.0.lock().unwrap().wont_stop = true,
            "leave" => {
                if self.history.has_agent() && self.history.runs() {
                    let tests = BackgroundTask {
                        id: "b1".into(),
                        subject: "Run the tests".into(),
                        since_ms: None,
                        is_left: false,
                        helper: None,
                    };
                    self.history
                        .fake
                        .say(EventKind::Background { tasks: vec![tests] });
                }
            }
            "begin" => {
                if self.history.has_agent() && !self.history.runs() {
                    let fake = &self.history.fake;
                    fake.say(EventKind::TurnStarted);
                    fake.say(EventKind::AgentMessage {
                        id: MessageId::made_at(now_ms()),
                        content: vec![Block::text("The tests ended")],
                    });
                    self.history.worker.settled().await;
                    self.told.began_by_itself = true;
                }
            }
            "limit" => {
                if self.history.has_agent() && self.history.runs() {
                    self.history.fake.say(EventKind::Paused {
                        window: "w".into(),
                        until_ms: now_ms(),
                        auto_resume: true,
                        tries_again: false,
                        cut_off: None,
                    });
                    self.history.fake.say(finished(TurnEnd::Finished));
                }
            }
            "quit" => {
                self.history.take("quit").await;
                self.told.holds = self.told.holds.filter(|holds| holds.outlasts_mehd());
            }
            _ => self.history.take(step).await,
        }
        self.history.worker.settled().await;
        self.told.began_by_itself &= !ends_it || self.history.runs();
    }

    async fn takes(&mut self, step: &str) -> Checked {
        let (began, held_before) = (self.commits(), self.told.holds);
        self.take(step).await;
        self.history.worker.settled().await;
        self.taken.push(Taken {
            began,
            done: self.commits(),
            after: self.told.clone(),
            what: step.to_owned(),
        });
        let heard = self.history.fake.its_session_has();
        let starts = |told: &&String| told.starts_with("send");
        let turns = heard.iter().filter(starts).count();
        let is_still_held = self.told.holds.is_some() && held_before == self.told.holds;
        let new = heard.iter().filter(starts).skip(self.heard_when_held);
        if is_still_held && !self.told.lets_start(new) {
            return Err(format!("it started by itself: {heard:#?}"));
        }
        self.heard_when_held = turns;
        self.told.check(&self.history.fake, false)
    }

    async fn play(&mut self, steps: &[&str]) -> Checked {
        for step in steps {
            let taken = self.takes(step).await;
            taken.map_err(|why| format!("after {step}, {why}"))?;
        }
        self.faults.lock().unwrap().kind = None;
        tokio::time::advance(WRITE_AGAIN).await;
        self.history.worker.settled().await;
        for step in ENDING {
            let taken = self.takes(step).await;
            taken.map_err(|why| format!("at the end, after {step}, {why}"))?;
        }
        ends_well(
            &self.history.fake,
            &self.history.worker,
            self.history.thread,
        )
        .await?;
        self.told.check(&self.history.fake, true)
    }

    async fn survives_every_stop(&self) -> Checked {
        let stops = std::mem::take(&mut *self.stops.lock().unwrap());
        for (at, stop) in stops.iter().enumerate().skip(1) {
            let commits = at + 1;
            let next = self.taken.iter().position(|taken| commits < taken.done);
            let next = next.unwrap_or(self.taken.len());
            let before = next.checked_sub(1).map(|at| &self.taken[at]);
            let during = self.taken.get(next).filter(|taken| taken.began < commits);
            let before = before.map_or_else(Told::default, |taken| taken.after.clone());
            let during = during.map(|taken| (&taken.after, &taken.what));
            for its_session in stop.agent.may_have() {
                let folder = stop.folder.join(format!("{its_session:?}"));
                std::fs::create_dir_all(&folder).unwrap();
                for file in ["threads.db", "threads.db-wal"] {
                    let _ = std::fs::copy(stop.folder.join(file), folder.join(file));
                }
                let fake = stop.agent.come_back(its_session);
                let (thread, kept) = (self.history.thread, folder.display());
                let went = after_a_stop(thread, &folder, fake, &before, during).await;
                let what = during.map(|(_, what)| what);
                went.map_err(|why| {
                    format!("stopped at commit {commits}, during {what:?}, in {kept}: {why}")
                })?;
            }
        }
        Ok(())
    }
}

async fn ends_well(fake: &Fake, worker: &Worker, thread: ThreadId) -> Checked {
    for _ in 0..MOST_TURNS_IT_TAKES {
        worker.settled().await;
        let summary = worker.summary(thread).unwrap();
        let has_agent = {
            let script = fake.0.lock().unwrap();
            script.say.as_ref().is_some_and(|say| !say.is_closed())
        };
        if summary.as_stored().running && !has_agent {
            return Err(format!("it runs without an agent: {summary:?}"));
        } else if summary.as_stored().running {
            fake.say(finished(TurnEnd::Finished));
        } else if summary.as_stored().due || summary.waits_for_you.is_some() {
            return Err(format!("it doesn't settle: {summary:?}"));
        } else {
            return Ok(());
        }
    }
    Err("it never settles".into())
}

async fn after_a_stop(
    thread: ThreadId,
    folder: &Path,
    fake: Fake,
    before: &Told,
    during: Option<(&Told, &String)>,
) -> Checked {
    let before_it = fake.heard().len();
    let store = Store::open(&folder.join("threads.db")).unwrap();
    let was_held_by = store.local(thread).unwrap().hold.why();
    let runtime = Arc::new(fake.clone());
    let worker = Worker::start(store, runtime.clone(), runtime).unwrap();
    worker.settled().await;
    if let Some((after, what)) = during.filter(|_| before.holds.is_none()) {
        finishes_what_began(
            &worker,
            &fake.heard()[before_it..],
            was_held_by,
            after,
            what,
        )?;
    }
    let holds = during.is_none() && before.holds.is_some_and(Holds::outlasts_mehd);
    let heard = fake.heard();
    if holds && !before.lets_start(heard.iter().skip(before_it)) {
        return Err(format!("it started by itself: {heard:#?}"));
    }
    let (last, person) = ("m0z", Some(DeviceId::made_at(1)));
    let sent = worker.send(thread, vec![Block::text(last)], person);
    sent.await.map_err(|error| error.to_string())?;
    ends_well(&fake, &worker, thread).await?;
    let check = |told: &Told| {
        let mut told = told.clone();
        told.messages.push(Message {
            word: last.to_owned(),
            id: MessageId::made_at(1),
            is_from_a_person: true,
        });
        told.check(&fake, true)
    };
    let first = check(before);
    match during {
        Some((after, _)) if first.is_err() => check(after),
        _ => first,
    }
}

fn finishes_what_began(
    worker: &Worker,
    new: &[String],
    was_held_by: Option<WaitsForYou>,
    after: &Told,
    what: &str,
) -> Checked {
    let (_, summary) = worker.all().unwrap().into_values().next().unwrap();
    let was_archived = what == "archive" && was_held_by == Some(WaitsForYou::Archived);
    let was_stopped = what == "stop" && was_held_by == Some(WaitsForYou::YouStoppedIt);
    if was_archived && summary.archived.is_none() {
        return Err(format!("it isn't archived: {summary:?}"));
    }
    if was_stopped && after.holds.is_some() && !new.is_empty() {
        return Err(format!("it was stopped, and started by itself: {new:#?}"));
    }
    if was_stopped && after.holds.is_none() && summary.waits_for_you.is_some() {
        return Err(format!("it holds what should go next: {summary:?}"));
    }
    Ok(())
}

async fn plays(steps: &[&str], seed: u64, fault: Option<(Fault, usize, usize)>) -> Checked {
    let mut story = Story::new(seed, fault);
    story.play(steps).await?;
    story.survives_every_stop().await
}

async fn shortest(
    mut steps: Vec<&str>,
    seed: u64,
    fault: Option<(Fault, usize, usize)>,
    mut why: String,
) -> (Vec<&str>, String) {
    let mut at = 0;
    while at < steps.len() {
        let mut fewer = steps.clone();
        fewer.remove(at);
        match plays(&fewer, seed, fault).await {
            Err(still) => (steps, why, at) = (fewer, still, 0),
            Ok(()) => at += 1,
        }
    }
    (steps, why)
}

fn steps_of(seed: u64) -> Vec<&'static str> {
    let mut dice = StdRng::seed_from_u64(seed);
    let known: Vec<_> = STEPS.split(", ").collect();
    let steps = (0..LENGTH).map(|_| *known.choose(&mut dice).unwrap());
    let split = |step: &'static str| match step {
        "ask natively" => vec![step],
        _ => step.split(' ').collect(),
    };
    steps.flat_map(split).collect()
}

fn fault_of(seed: u64) -> Option<(Fault, usize, usize)> {
    let mut dice = StdRng::seed_from_u64(seed.wrapping_mul(7919));
    let kind = *[None, Some(Fault::Full), Some(Fault::Locked)]
        .choose(&mut dice)
        .unwrap();
    kind.map(|kind| (kind, dice.random_range(1..40), dice.random_range(0..6)))
}

async fn plays_as_written(story: &str) -> Checked {
    let (steps, fault) = story.split_once(" with ").unwrap_or((story, ""));
    let steps: Vec<_> = steps.split(", ").collect();
    let fault: Vec<_> = fault.split(' ').collect();
    let number = |text: &str| text.parse::<usize>().unwrap();
    let fault = match fault[..] {
        ["full", first, more] => Some((Fault::Full, number(first), number(more))),
        ["locked", first, more] => Some((Fault::Locked, number(first), number(more))),
        _ => None,
    };
    plays(&steps, 1, fault).await
}

macro_rules! once_went_wrong {
    ($($name:ident => $story:literal,)*) => {
        $(
            #[tokio::test(start_paused = true)]
            async fn $name() {
                let played = plays_as_written($story).await;
                played.unwrap_or_else(|why| panic!("{}: {why}", $story));
            }
        )*
    };
}

once_went_wrong! {
    once_went_wrong_01 => "send, hear, hear, crash, die, hear, finish, lose with locked 14 0",
    once_went_wrong_02 => "send, ask natively, quit, refuse, answer, ask",
    once_went_wrong_03 => "send, stop, quit with locked 2 5",
    once_went_wrong_04 => "archive, send, finish, doubt, send, edit, send, crash, send, stop with locked 17 2",
    once_went_wrong_05 => "send, stop, archive, hear",
    once_went_wrong_06 => "send, stop, hear with full 5 3",
    once_went_wrong_07 => "check, wait, send, step, app, ask, answer, finish, lose with locked 4 3",
    once_went_wrong_08 => "app, send, refuse with locked 4 1",
    once_went_wrong_09 => "app, hear, lose, finish, ask with locked 11 5",
    once_went_wrong_10 => "hear, crash, check, crash with full 8 2",
    once_went_wrong_11 => "send, linger, stop, limit",
    once_went_wrong_12 => "send, hear, limit, stop with locked 7 1",
    once_went_wrong_13 => "send, edit, send, edit, app, limit, stop with locked 11 5",
    once_went_wrong_14 => "send, send, linger, stop, check, ask natively, quit with full 9 5",
    once_went_wrong_15 => "hear, app, wait, edit, lose, edit with full 10 1",
    once_went_wrong_16 => "deaf, send, stop",
    once_went_wrong_17 => "deaf, send, send, recover, stop",
    once_went_wrong_18 => "send, eager, send, stop",
    once_went_wrong_19 => "send, archive",
    once_went_wrong_20 => "send, eager, send, archive",
}

async fn play_seed(seed: u64) {
    let (steps, fault) = (steps_of(seed), fault_of(seed));
    if let Err(why) = plays(&steps, seed, fault).await {
        let (few, why) = shortest(steps.clone(), seed, fault, why).await;
        panic!(
            "seed {seed}, {steps:?} with {fault:?}\n{why}\nThe shortest: {few:?}\nAgain: \
             STORIES={seed} {AGAIN}"
        );
    }
}

macro_rules! no_story_at_commit {
    ($($name:ident => $seed:literal,)*) => {
        $(
            #[tokio::test(start_paused = true)]
            async fn $name() {
                if std::env::var_os("STORIES").is_some() {
                    return;
                }
                play_seed($seed).await;
            }
        )*
    };
}

no_story_at_commit! {
    no_story_seed_01 => 1,
    no_story_seed_02 => 2,
    no_story_seed_03 => 3,
    no_story_seed_04 => 4,
    no_story_seed_05 => 5,
    no_story_seed_06 => 6,
    no_story_seed_07 => 7,
    no_story_seed_08 => 8,
    no_story_seed_09 => 9,
    no_story_seed_10 => 10,
    no_story_seed_11 => 11,
    no_story_seed_12 => 12,
}

fn in_its_own_time<T>(plays: impl Future<Output = T>) -> T {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    let runtime = runtime.enable_all().start_paused(true).build().unwrap();
    runtime.block_on(plays)
}

fn play_at_once(seeds: &[u64]) {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let share = seeds.len().div_ceil((cores / 4).max(1));
    std::thread::scope(|scope| {
        for seeds in seeds.chunks(share) {
            scope.spawn(move || {
                seeds
                    .iter()
                    .for_each(|seed| in_its_own_time(play_seed(*seed)))
            });
        }
    });
}

#[test]
fn no_story_loses_repeats_or_reorders_what_an_agent_is_told_wherever_mehd_stops() {
    let Ok(asked) = std::env::var("STORIES") else {
        return;
    };
    let (first, last) = match asked.as_str() {
        story if story.starts_with(|c: char| c.is_ascii_alphabetic()) => {
            let played = in_its_own_time(plays_as_written(story));
            return played.unwrap_or_else(|why| panic!("{why}"));
        }
        seeds => {
            let (first, last) = seeds.split_once('-').unwrap_or((seeds, seeds));
            (first.parse().unwrap(), last.parse().unwrap())
        }
    };
    play_at_once(&(first..=last).collect::<Vec<_>>());
}
