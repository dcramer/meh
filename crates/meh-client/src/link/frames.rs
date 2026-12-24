use meh_link::{
    api::{AgentIsAt, Drew, Frame, Shows, screen::FollowScreen, threads::DrewScreen},
    client::{Client, ClientError, Stream},
};
use std::time::Duration;
use tokio::{
    sync::{mpsc, watch},
    task::AbortHandle,
    time::{Instant, sleep},
};

const SHOWS_AGAIN_AFTER: Duration = Duration::from_secs(1);
const SAYS_AGAIN_AFTER: Duration = Duration::from_secs(1);
const FRAMES_WAITING: usize = 2;

pub struct Frames {
    frames: mpsc::Receiver<(Frame, Drawing)>,
    agent: watch::Receiver<Option<AgentIsAt>>,
    task: AbortHandle,
}

type Drawn = Option<(u64, Instant)>;

pub struct Drawing(Option<(watch::Sender<Drawn>, u64)>);

impl Drawing {
    pub fn is_over(self) {
        if let Some((reports, number)) = self.0 {
            reports.send_replace(Some((number, Instant::now())));
        }
    }
}

impl Frames {
    pub async fn next(&mut self) -> Option<(Frame, Drawing)> {
        self.frames.recv().await
    }

    pub fn has_more(&self) -> bool {
        !self.frames.is_empty()
    }

    pub fn agent(&self) -> watch::Receiver<Option<AgentIsAt>> {
        self.agent.clone()
    }

    pub(super) fn start(spawns: impl FnOnce(Follows) -> AbortHandle) -> Self {
        let (out, frames) = mpsc::channel(FRAMES_WAITING);
        let (moves, agent) = watch::channel(None);
        Self {
            frames,
            agent,
            task: spawns(Follows { out, moves }),
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) struct Follows {
    out: mpsc::Sender<(Frame, Drawing)>,
    moves: watch::Sender<Option<AgentIsAt>>,
}

impl Follows {
    pub async fn shows_once(self, first: Option<Frame>, agent: Option<AgentIsAt>) {
        self.moves.send_replace(agent);
        if let Some(frame) = first {
            let _ = self.out.send((frame, Drawing(None))).await;
        }
        self.out.closed().await;
    }

    pub async fn follows(self, client: Client, asked: FollowScreen) {
        loop {
            let watch = rand::random();
            let asked = FollowScreen {
                watch: Some(watch),
                ..asked.clone()
            };
            if let Ok(stream) = client.follow(asked.clone()).await {
                let (reports, drawn) = watch::channel(None);
                tokio::select! {
                    () = self.reads(stream, &reports) => {}
                    () = says(&client, &asked, watch, drawn) => {}
                }
            }
            tokio::select! {
                () = self.out.closed() => return,
                () = sleep(SHOWS_AGAIN_AFTER) => {}
            }
        }
    }

    async fn reads(&self, mut stream: Stream<Shows>, reports: &watch::Sender<Drawn>) {
        let mut is_paced = false;
        loop {
            let shows = match stream.next().await {
                Ok(shows) => shows,
                Err(ClientError::Unreadable(_)) => continue,
                Err(_) => return,
            };
            match shows {
                Shows::Paced { paced } => is_paced = paced,
                Shows::Agent { agent } => {
                    self.moves.send_replace(Some(agent));
                }
                Shows::Frame(frame) => {
                    let number = frame.number.filter(|_| is_paced);
                    let drawing = number.map(|number| (reports.clone(), number));
                    if self.out.send((frame, Drawing(drawing))).await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

async fn says(
    client: &Client,
    asked: &FollowScreen,
    watch: u64,
    mut drawn: watch::Receiver<Drawn>,
) {
    while drawn.changed().await.is_ok() {
        let Some((number, at)) = *drawn.borrow_and_update() else {
            continue;
        };
        let ago = at.elapsed().as_millis();
        let said = client.ask(DrewScreen {
            thread: asked.thread,
            by: asked.by.clone(),
            id: asked.id.clone(),
            drew: Drew {
                watch,
                number,
                ago_ms: ago.try_into().unwrap_or(u64::MAX),
            },
        });
        if said.await.is_err() {
            sleep(SAYS_AGAIN_AFTER).await;
            drawn.mark_changed();
        }
    }
    std::future::pending().await
}
