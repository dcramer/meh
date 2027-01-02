use crate::{
    actions::wasnt_sent,
    link::{Asked, Following, Frames, Link, ReconnectBackoff},
};
use meh_link::{
    api::{
        Fetched, OnScreen, Said,
        screen::FollowScreen,
        terminals::{ResizeTerminal, TerminalNews, TypeInTerminal},
        threads::{FetchFromPort, UsePanel, UseScreen},
        tunnel::ConnectToPort,
    },
    client::ClientError,
    pairing::Bytes,
    tunnel::Tunnel,
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    ui::{Shown, TERMINAL_PANEL},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::AbortHandle,
    time::{sleep, timeout},
};

const KEEPS_WHATS_TYPED_FOR: Duration = Duration::from_secs(30);
const BETWEEN_TRIES: Duration = Duration::from_millis(200);
const MOST_AT_ONCE: usize = 64 * 1024;

#[derive(Clone)]
pub struct LiveSessions {
    link: Link,
    writers: Writers,
}

#[derive(Clone, Default)]
pub(crate) struct Writers(Arc<Mutex<ByTerminal>>);

type ByTerminal = BTreeMap<(DeviceId, String), Weak<Writer>>;

pub struct Terminal {
    pub news: Following<TerminalNews>,
    pub keys: Keys,
}

pub struct Keys(Arc<Writer>);

struct Writer {
    does: UnboundedSender<Does>,
    is_over: AtomicBool,
    task: AbortHandle,
}

impl Writers {
    fn of(&self, link: &Link, device: DeviceId, terminal: &str) -> Keys {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, its| its.strong_count() > 0);
        let of = (device, terminal.to_owned());
        let its = all.get(&of).and_then(Weak::upgrade);
        if let Some(its) = its.filter(|its| !its.is_over.load(Ordering::Acquire)) {
            return Keys(its);
        }
        let (does, waits) = unbounded_channel();
        let sends = in_order(link.clone(), device, terminal.to_owned(), waits);
        let task = link.starts(sends);
        let its = Arc::new(Writer {
            does,
            is_over: AtomicBool::new(false),
            task,
        });
        all.insert(of, Arc::downgrade(&its));
        Keys(its)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Does {
    Types(Vec<u8>),
    Is { rows: u16, columns: u16 },
}

impl Keys {
    pub fn types(&self, bytes: Vec<u8>) {
        for part in bytes.chunks(MOST_AT_ONCE) {
            let _ = self.0.does.send(Does::Types(part.to_vec()));
        }
    }

    pub fn are_over(&self) {
        self.0.is_over.store(true, Ordering::Release);
        self.0.task.abort();
    }

    pub fn is_now(&self, rows: u16, columns: u16) {
        let _ = self.0.does.send(Does::Is { rows, columns });
    }
}

impl LiveSessions {
    pub(crate) fn on(link: Link, writers: Writers) -> Self {
        Self { link, writers }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the terminal that opens is its answer"
    )]
    pub fn opens_terminal(&self, thread: ThreadId) -> Asked<Shown> {
        self.link.tell(UsePanel {
            thread,
            panel: TERMINAL_PANEL.to_owned(),
            action: Value::Null,
        })
    }

    pub fn terminal(&self, device: DeviceId, terminal: String) -> Terminal {
        let keys = self.writers.of(&self.link, device, &terminal);
        let news = self.link.follow_terminal(device, terminal);
        Terminal { news, keys }
    }

    pub fn follow_terminal(
        &self,
        device: DeviceId,
        terminal: String,
        after: u64,
    ) -> Following<TerminalNews> {
        self.link.follow_terminal_from(device, terminal, after)
    }

    pub fn screens(&self, thread: ThreadId) -> Following<Result<Vec<OnScreen>, ClientError>> {
        self.link.follow_screens(thread)
    }

    pub fn screen(&self, asked: FollowScreen) -> Frames {
        self.link.follow_screen(asked)
    }

    #[expect(clippy::disallowed_methods, reason = "the screen shows what it does")]
    pub fn uses(&self, asked: UseScreen) -> Asked<Option<Said>> {
        self.link.tell(asked)
    }

    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.link.spawn(work);
    }

    #[expect(clippy::disallowed_methods, reason = "it reads from a port")]
    pub fn fetches(&self, asked: FetchFromPort) -> Asked<Fetched> {
        self.link.tell(asked)
    }

    pub fn connect(&self, asked: ConnectToPort) -> Asked<Tunnel> {
        self.link.connect(asked)
    }

    pub fn runs<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> Asked<T> {
        self.link.run(work)
    }
}

fn joins(waits: &mut VecDeque<Does>, next: Does) {
    match (waits.back_mut(), next) {
        (Some(Does::Types(before)), Does::Types(more))
            if before.len() + more.len() <= MOST_AT_ONCE =>
        {
            before.extend(more);
        }
        (
            Some(Does::Is { rows, columns }),
            Does::Is {
                rows: r,
                columns: c,
            },
        ) => {
            (*rows, *columns) = (r, c);
        }
        (_, next) => waits.push_back(next),
    }
}

async fn in_order(
    link: Link,
    device: DeviceId,
    terminal: String,
    mut does: UnboundedReceiver<Does>,
) {
    let mut waits = VecDeque::new();
    loop {
        if waits.is_empty() {
            let Some(next) = does.recv().await else {
                return;
            };
            waits.push_back(next);
        }
        while let Ok(next) = does.try_recv() {
            joins(&mut waits, next);
        }
        let Some(next) = waits.pop_front() else {
            continue;
        };
        let went = until_it_leaves(&link, device, &terminal, &next).await;
        if went.is_err() && matches!(next, Does::Types(_)) {
            while let Ok(next) = does.try_recv() {
                joins(&mut waits, next);
            }
            waits.retain(|it| matches!(it, Does::Is { .. }));
        }
    }
}

#[expect(clippy::disallowed_methods, reason = "the terminal shows what it does")]
async fn until_it_leaves(
    link: &Link,
    device: DeviceId,
    terminal: &str,
    does: &Does,
) -> Result<(), ClientError> {
    let send = async || match does {
        Does::Types(bytes) => {
            let bytes = Bytes(bytes.clone());
            let terminal = terminal.to_owned();
            let asked = TypeInTerminal {
                device,
                terminal,
                bytes,
            };
            link.tell(asked).while_its_wanted().await
        }
        Does::Is { rows, columns } => {
            let (rows, columns) = (*rows, *columns);
            let terminal = terminal.to_owned();
            let asked = ResizeTerminal {
                device,
                terminal,
                rows,
                columns,
            };
            link.tell(asked).while_its_wanted().await
        }
    };
    let again = async {
        let mut patience = ReconnectBackoff::of_an_app();
        loop {
            match send().await {
                Err(error) if wasnt_sent(&error) => {
                    tokio::join!(link.waits(&mut patience), sleep(BETWEEN_TRIES));
                }
                went => return went,
            }
        }
    };
    let gone = timeout(KEEPS_WHATS_TYPED_FOR, again).await;
    gone.unwrap_or(Err(ClientError::Lost))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::stub_gateway::Says;
    use serde_json::{Value, json};

    fn away() -> Result<Value, ClientError> {
        let address = "atlas".to_owned();
        Err(ClientError::Unreachable { address })
    }

    async fn asked(answers: Vec<Result<Value, ClientError>>, all: Vec<Does>) -> Vec<Value> {
        let says = Arc::<Says>::default();
        answers.into_iter().for_each(|it| says.will_say(it));
        let (sends, does) = unbounded_channel();
        all.into_iter().for_each(|it| drop(sends.send(it)));
        drop(sends);
        let device = DeviceId::made_at(1);
        in_order(says.link(), device, "one".into(), does).await;
        says.asked_for().into_iter().map(|(_, it)| it).collect()
    }

    fn keys(keys: &str) -> Does {
        Does::Types(keys.as_bytes().to_vec())
    }

    fn size() -> Does {
        let (rows, columns) = (30, 100);
        Does::Is { rows, columns }
    }

    fn typed(asked: &[Value]) -> Vec<Vec<u8>> {
        let its = asked.iter().filter_map(|it| it.get("bytes"));
        its.map(|it| serde_json::from_value::<Bytes>(it.clone()).unwrap().0)
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn whats_typed_goes_in_order_and_together() {
        let ok = || Ok(Value::Null);
        let answers = vec![away(), away(), ok(), ok()];
        let asked = asked(answers, vec![keys("l"), keys("s"), keys("\r"), size()]).await;
        assert_eq!(
            typed(&asked),
            vec![b"ls\r".to_vec(); 3],
            "it never left before"
        );
        assert_eq!(asked[3]["rows"], json!(30));
    }

    #[tokio::test(start_paused = true)]
    async fn what_may_have_arrived_isnt_typed_twice_and_nothing_follows_it() {
        let answers = vec![Err(ClientError::Lost), Ok(Value::Null)];
        let asked = asked(answers, vec![keys("rm x"), size(), keys("y\r")]).await;
        assert_eq!(typed(&asked), vec![b"rm x".to_vec()]);
        assert_eq!(asked.len(), 2, "its size still arrives");
    }

    #[tokio::test(start_paused = true)]
    async fn a_size_that_didnt_arrive_takes_no_keys_with_it() {
        let answers = vec![Err(ClientError::Lost), Ok(Value::Null)];
        let asked = asked(answers, vec![size(), keys("ls\r")]).await;
        assert_eq!(typed(&asked), vec![b"ls\r".to_vec()]);
    }

    #[test]
    fn a_long_paste_goes_in_parts() {
        let mut waits = VecDeque::from([Does::Types(vec![b'a'; MOST_AT_ONCE])]);
        joins(&mut waits, Does::Types(vec![b'b']));
        assert_eq!(waits.len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn two_views_of_a_terminal_share_its_keys_until_both_are_gone() {
        let says = Arc::<Says>::default();
        [away(), Ok(Value::Null)]
            .into_iter()
            .for_each(|it| says.will_say(it));
        let (link, all) = (says.link(), Writers::default());
        let device = DeviceId::made_at(1);
        let [before, after] = [(); 2].map(|()| all.of(&link, device, "one"));
        before.types(b"l".to_vec());
        after.types(b"s\r".to_vec());
        drop(before);
        sleep(BETWEEN_TRIES * 5).await;
        let typed = typed_of(&says);
        assert_eq!(typed.last(), Some(&b"ls\r".to_vec()));
        after.types(b"x".to_vec());
        drop(after);
        sleep(BETWEEN_TRIES * 5).await;
        assert!(typed_of(&says).is_empty(), "nobody has it open");
    }

    #[tokio::test(start_paused = true)]
    async fn what_waits_for_a_terminal_that_closed_isnt_typed_into_the_next_one() {
        let says = Arc::<Says>::default();
        says.will_say(away());
        let (link, all) = (says.link(), Writers::default());
        let device = DeviceId::made_at(1);
        let [here, elsewhere] = [(); 2].map(|()| all.of(&link, device, "one"));
        here.types(b"rm x\r".to_vec());
        sleep(BETWEEN_TRIES / 2).await;
        assert_eq!(typed_of(&says), [b"rm x\r".to_vec()]);
        here.are_over();
        let next = all.of(&link, device, "one");
        elsewhere.are_over();
        says.will_say(Ok(Value::Null));
        all.of(&link, device, "one").types(b"ls\r".to_vec());
        sleep(BETWEEN_TRIES * 5).await;
        assert_eq!(typed_of(&says), [b"ls\r".to_vec()]);
        drop(next);
    }

    fn typed_of(says: &Says) -> Vec<Vec<u8>> {
        let asked = says.asked_for().into_iter();
        let asked = asked.map(|(_, it)| it).collect::<Vec<_>>();
        typed(&asked)
    }
}
