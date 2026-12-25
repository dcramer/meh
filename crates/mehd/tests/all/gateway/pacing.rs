use super::{
    extensions::{TOY, package, pictured},
    *,
};
use meh_client::link::{Drawing, Frames, Link};
use meh_link::api::{Frame, screen::FollowScreen};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{Instant, sleep_until},
};

const AS_IT_GOES: Duration = Duration::from_secs(3);
const MEASURED: Duration = Duration::from_secs(12);
const DECODES: Duration = Duration::from_millis(3);

fn of(thread: ThreadId, takes_video: bool) -> FollowScreen {
    FollowScreen {
        thread,
        by: TOY.to_owned(),
        id: "a".to_owned(),
        takes_video,
        takes_agent: false,
        watch: None,
    }
}

impl Remote {
    async fn has_a_toy(&self) {
        self.ready().await;
        let toy = package(include_str!("toy.mjs"));
        change(&self.app, [Asks::Extension(toy)]).await;
    }

    async fn makes(&self, name: &str, (tool, how): (&str, Value)) -> ThreadId {
        let thread = self.start(name).await;
        self.serves(thread, true).await;
        self.calls(thread, tool, how).await.unwrap();
        let show = json!({"picture": "0\n", "title": "a", "video": tool == "records"});
        self.calls(thread, "show", show).await.unwrap();
        let open = async || self.opens(thread, 0).await;
        meh_testing::until(open, |open| !open.all.is_empty()).await;
        thread
    }

    async fn link(&self, line: Option<Line>) -> Link {
        let code = self.net.gateway.new_code();
        let (mut paired, key) = self.net.pairs(code, "phone", DeviceKind::App).await;
        if let Some(line) = line {
            paired.addresses = vec![line.leads_to(paired.addresses[0].clone()).await];
        }
        Link::new(paired, key, tokio::runtime::Handle::current()).unwrap()
    }
}

async fn picture(frames: &mut Frames) -> (String, Drawing) {
    let (frame, drawing) = soon(frames.next()).await.unwrap();
    (words(&frame), drawing)
}

fn words(frame: &Frame) -> String {
    String::from_utf8_lossy(&frame.bytes.0[4..]).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_gets_the_next_picture_once_it_drew_the_last() {
    let remote = remote().await;
    remote.has_a_toy().await;
    let thread = remote.start("One").await;
    remote.serves(thread, true).await;
    let shows = async |picture: &str| {
        let show = json!({"picture": picture, "title": "a"});
        remote.calls(thread, "show", show).await.unwrap();
    };
    shows("one").await;
    let link = remote.link(None).await;
    let mut frames = link.follow_screen(of(thread, false));
    let (one, drawing) = picture(&mut frames).await;
    assert_eq!(one, "one");
    let mut older = remote.follows(thread, false).await.unwrap();
    shows("two").await;
    shows("three").await;
    while words(&soon(pictured(&mut older)).await) != "three" {}
    drawing.is_over();
    let (next, drawing) = picture(&mut frames).await;
    assert_eq!(next, "three", "it wasn't held back");
    drawing.is_over();
    shows("four").await;
    assert_eq!(picture(&mut frames).await.0, "four");
}

#[derive(Clone, Copy)]
struct Line {
    mbit: f64,
    one_way: Duration,
}

impl Line {
    async fn leads_to(self, to: String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            while let Ok((near, _)) = listener.accept().await {
                let far = TcpStream::connect(&to).await.unwrap();
                near.set_nodelay(true).unwrap();
                far.set_nodelay(true).unwrap();
                let (near_in, near_out) = near.into_split();
                let (far_in, far_out) = far.into_split();
                tokio::spawn(self.carries(near_in, far_out));
                tokio::spawn(self.carries(far_in, near_out));
            }
        });
        at
    }

    async fn carries(
        self,
        mut from: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        mut to: impl tokio::io::AsyncWrite + Unpin,
    ) {
        let (out, mut on_the_way) = tokio::sync::mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
        tokio::spawn(async move {
            let (mut some, mut is_free) = ([0; 1500], Instant::now());
            while let Ok(many @ 1..) = from.read(&mut some).await {
                let takes = Duration::from_secs_f64(many as f64 * 8. / self.mbit / 1e6);
                is_free = is_free.max(Instant::now()) + takes;
                let its = (is_free + self.one_way, some[..many].to_vec());
                if out.send(its).is_err() {
                    return;
                }
            }
        });
        while let Some((due, some)) = on_the_way.recv().await {
            sleep_until(due).await;
            if to.write_all(&some).await.is_err() {
                return;
            }
        }
    }
}

pub(super) fn now_ms() -> f64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_secs_f64() * 1000.
}

async fn watches(mut frames: Frames, one_way: Duration) -> String {
    let ms = |time: Duration| time.as_secs_f64() * 1000.;
    let from = now_ms() + ms(AS_IT_GOES);
    let mut ages = vec![];
    while now_ms() < from + ms(MEASURED) {
        let (words, drawing) = picture(&mut frames).await;
        meh_testing::pretend_it_takes(DECODES).await;
        drawing.is_over();
        let drawn: f64 = words.lines().next().unwrap().parse().unwrap();
        if now_ms() > from && drawn > 0. {
            ages.push(now_ms() - drawn + ms(one_way));
        }
    }
    ages.sort_by(f64::total_cmp);
    let at = |part: f64| ages[(ages.len() as f64 * part) as usize];
    let a_second = ages.len() as f64 / MEASURED.as_secs_f64();
    format!(
        "{:4.0} ms, at most {:4.0} for 95%, {a_second:4.1} a second",
        at(0.5),
        at(0.95)
    )
}

async fn on_slow_lines(made: (&str, Value)) {
    let remote = remote().await;
    remote.has_a_toy().await;
    let line = |mbit, one_way| Line {
        mbit,
        one_way: Duration::from_millis(one_way),
    };
    let lines = [
        ("beside it", None),
        ("20 Mbit/s, 60 ms", Some(line(20., 30))),
        ("10 Mbit/s, 60 ms", Some(line(10., 30))),
        ("5 Mbit/s, 80 ms", Some(line(5., 40))),
        ("2 Mbit/s, 120 ms", Some(line(2., 60))),
        ("1 Mbit/s, 120 ms", Some(line(1., 60))),
    ];
    let mut all = vec![];
    for (name, line) in lines {
        let thread = remote.makes(name, made.clone()).await;
        let asked = of(thread, made.0 == "records");
        let frames = remote.link(line).await.follow_screen(asked);
        let one_way = line.map_or(Duration::ZERO, |line| line.one_way);
        all.push((name, tokio::spawn(watches(frames, one_way))));
    }
    for (name, its) in all {
        println!("{name:18} {}", its.await.unwrap());
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "gives a number"]
async fn how_late_a_picture_is_on_a_slow_connection() {
    on_slow_lines(("draws", json!({"bytes": 43_000, "takes": 20}))).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "gives a number"]
async fn how_late_a_film_is_on_a_slow_connection() {
    let three_mbit = json!({"bytes": 12_500, "whole": 60_000, "each": 33});
    on_slow_lines(("records", three_mbit)).await;
}
