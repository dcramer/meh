use meh_proto::speech::{Heard, Order, Trouble};
use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Instant,
};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    process::{Child, Command},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::AbortHandle,
};
use tracing::Instrument as _;

pub fn program() -> Option<PathBuf> {
    let app = std::env::current_exe().ok()?;
    let name = format!("meh-speech{}", std::env::consts::EXE_SUFFIX);
    let program = app.parent()?.join("speech").join(name);
    program.is_file().then_some(program)
}

#[derive(Debug)]
pub struct Helper {
    orders: UnboundedSender<Order>,
    runs: AbortHandle,
}

impl Helper {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        program: PathBuf,
        model: PathBuf,
    ) -> (Self, UnboundedReceiver<Heard>) {
        let (orders, ordered) = unbounded_channel();
        let (hears, heard) = unbounded_channel();
        let span = tracing::info_span!("speech", ready_ms = tracing::field::Empty);
        let run = async move {
            let why = match start(&program, &model) {
                Ok(child) => match run(child, ordered, &hears).await {
                    Ok(()) => "it stopped by itself".to_owned(),
                    Err(error) => error.to_string(),
                },
                Err(error) => error.to_string(),
            };
            tracing::warn!("exception.message" = why, "speech to text ended");
            let _ = hears.send(Heard::Failed(Trouble::Engine(why)));
        };
        let runs = runtime.spawn(run.instrument(span)).abort_handle();
        (Self { orders, runs }, heard)
    }

    pub fn tell(&self, order: Order) {
        let _ = self.orders.send(order);
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.runs.abort();
    }
}

fn start(program: &Path, model: &Path) -> io::Result<Child> {
    let mut command = std::process::Command::new(program);
    crate::without_window(&mut command);
    Command::from(command)
        .arg(model)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
}

async fn run(
    mut child: Child,
    mut ordered: UnboundedReceiver<Order>,
    hears: &UnboundedSender<Heard>,
) -> io::Result<()> {
    let closed = || io::Error::from(io::ErrorKind::BrokenPipe);
    let mut to = child.stdin.take().ok_or_else(closed)?;
    let mut said = BufReader::new(child.stdout.take().ok_or_else(closed)?).lines();
    let mut notes = BufReader::new(child.stderr.take().ok_or_else(closed)?).lines();
    let started = Instant::now();
    let mut stopped = None;
    let mut notes_end = false;
    loop {
        tokio::select! {
            order = ordered.recv() => {
                let Some(order) = order else { return Ok(()) };
                if order == Order::Stop {
                    stopped = Some(Instant::now());
                }
                let mut line = serde_json::to_vec(&order)?;
                line.push(b'\n');
                to.write_all(&line).await?;
                to.flush().await?;
            }
            line = said.next_line() => {
                let Some(line) = line? else {
                    let status = child.wait().await?;
                    return Err(io::Error::other(format!("it ended with {status}")));
                };
                let heard = serde_json::from_str(&line)?;
                match &heard {
                    Heard::Ready { runs_on } => {
                        let ready_ms = started.elapsed().as_millis() as u64;
                        tracing::Span::current().record("ready_ms", ready_ms);
                        tracing::info!(ready_ms, runs_on, "speech to text is ready");
                    }
                    Heard::Text(_) => {
                        let took_ms = stopped.take().map(|it| it.elapsed().as_millis() as u64);
                        tracing::info!(took_ms, "turned speech into text");
                    }
                    Heard::Failed(trouble) => tracing::warn!(?trouble, "couldn't listen"),
                    Heard::Level(_) | Heard::SoFar(_) => {}
                }
                if hears.send(heard).is_err() {
                    return Ok(());
                }
            }
            note = notes.next_line(), if !notes_end => match note? {
                Some(note) => tracing::debug!(note, "speech engine"),
                None => notes_end = true,
            },
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use meh_testing::{Scoped, TestDir};

    async fn next(heard: &mut UnboundedReceiver<Heard>) -> Heard {
        meh_testing::soon(heard.recv()).await.unwrap()
    }

    fn pretend(text: &str) -> Scoped<PathBuf> {
        let program = TestDir::new().holds(|folder| folder.join("meh-speech"));
        crate::pretend::program(&program, text);
        program
    }

    #[tokio::test]
    async fn it_takes_orders_and_says_what_it_hears() {
        let program = pretend(
            "#!/bin/sh\necho '{\"ready\":{\"runs_on\":\"'$1'\"}}'\nwhile read -r order; do case $order in *Cramer*) order='\"hints\"';; esac; echo '{\"text\":'$order'}'; done\n",
        );
        let runtime = tokio::runtime::Handle::current();
        let (helper, mut heard) = Helper::start(&runtime, program.clone(), "model".into());
        let words = vec!["Cramer".to_owned()];
        helper.tell(Order::Hints(words));
        helper.tell(Order::Start);
        helper.tell(Order::Stop);
        let runs_on = "model".to_owned();
        assert_eq!(next(&mut heard).await, Heard::Ready { runs_on });
        assert_eq!(next(&mut heard).await, Heard::Text("hints".into()));
        assert_eq!(next(&mut heard).await, Heard::Text("start".into()));
        assert_eq!(next(&mut heard).await, Heard::Text("stop".into()));
        drop(helper);
        assert_eq!(heard.recv().await, None);
    }

    #[tokio::test]
    async fn a_crash_is_said_and_not_waited_for() {
        let runtime = tokio::runtime::Handle::current();
        let stops = pretend("#!/bin/sh\nexit 3\n");
        for program in [stops.clone(), "/nowhere".into()] {
            let (_helper, mut heard) = Helper::start(&runtime, program, "model".into());
            let failed = next(&mut heard).await;
            assert!(
                matches!(failed, Heard::Failed(Trouble::Engine(_))),
                "{failed:?}"
            );
            assert_eq!(heard.recv().await, None);
        }
    }
}
