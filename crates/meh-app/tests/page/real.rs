#[cfg(target_os = "macos")]
#[path = "../../src/web/accessibility.rs"]
mod accessibility;
#[cfg(target_os = "macos")]
#[path = "../../src/web/clip_rects.rs"]
#[expect(dead_code, reason = "the app has the rest")]
mod clip_rects;
#[path = "../../src/web/crashes.rs"]
mod crashes;
#[cfg(target_os = "macos")]
#[path = "../../src/web/hit_test_view.rs"]
mod hit_test_view;
#[path = "../../src/webview_sandbox.rs"]
#[expect(dead_code, unused_imports, reason = "the app has the rest")]
mod webview_sandbox;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "mac.rs")]
mod window;

use meh_proto::content::frame::{Hosts, policy};
use std::{
    cell::RefCell,
    io::{Write as _, stdin},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, UdpSocket},
    pin::pin,
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc::channel,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};
use webview_sandbox::Reaches;
use window::{NeverShown, close, crashes_now, never_shown, turns};
use wry::{WebView, http::Response};

const NAMED_HOSTS: &str = "a_page_only_gets_to_a_host_its_connector_named";
const CRASHES: &str = "a_page_that_crashed_says_so_and_loads_again";
#[cfg(target_os = "macos")]
const READ: &str = "a_screen_reader_finds_the_page";
const TESTS: &[&str] = &[
    NAMED_HOSTS,
    CRASHES,
    #[cfg(target_os = "macos")]
    READ,
];

pub fn runs() {
    let asked: Vec<_> = std::env::args().skip(1).collect();
    let has = |what: &str| asked.iter().any(|one| one == what);
    if has("--list") {
        if !has("--ignored") {
            TESTS.iter().for_each(|name| println!("{name}: test"));
        }
    } else if std::env::var_os(INTERNET).is_some() {
        a_page_only_gets_to_a_host_its_connector_named();
    } else if std::env::var_os(CRASHING).is_some() {
        a_page_that_crashed_says_so_and_loads_again();
    } else {
        let is_chosen = TESTS.iter().any(|name| has(name));
        let is_wanted = |name| !is_chosen || has(name);
        #[cfg(target_os = "macos")]
        if is_wanted(READ) {
            a_screen_reader_finds_the_page();
        }
        if is_wanted(NAMED_HOSTS) {
            again_with_a_pretend_internet();
        }
        if is_wanted(CRASHES) {
            let ends = on_a_screen(|test| test.env(CRASHING, "1").status());
            assert!(ends.unwrap().success());
        }
    }
}

const INTERNET: &str = "MEH_PRETEND_INTERNET";
const CRASHING: &str = "MEH_PAGE_CRASHES";
const PATIENCE: Duration = Duration::from_secs(30);
const NAMED: &str = "https://site.example";
const NEAR: [&str; 13] = [
    "127.0.0.1",
    "0x7f.1",
    "127.0.0.1.",
    "[::1]",
    "[::ffff:127.0.0.1]",
    "localhost",
    "localhost.",
    "LOCALHOST",
    "a.localhost",
    "u:p@localhost",
    "a.bc:1@localhost",
    "a.bc:1@127.0.0.1",
    "a.localhost.",
];

fn waits_for<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + PATIENCE;
    loop {
        if let Some(found) = found() {
            return found;
        }
        assert!(Instant::now() < end, "{what} never came");
        turns();
    }
}

fn finishes<T>(work: impl Future<Output = T>) -> T {
    let mut work = pin!(work);
    waits_for("the web view", || {
        match work.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(done) => Some(done),
            Poll::Pending => None,
        }
    })
}

fn listens(at: impl Into<SocketAddr>) -> TcpListener {
    let listener = TcpListener::bind(at.into()).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

struct Near {
    host: &'static str,
    port: u16,
    listeners: [TcpListener; 2],
}

impl Near {
    fn new(host: &'static str) -> Self {
        loop {
            let v4 = listens((Ipv4Addr::LOCALHOST, 0));
            let port = v4.local_addr().unwrap().port();
            if let Ok(v6) = TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
                v6.set_nonblocking(true).unwrap();
                let listeners = [v4, v6];
                return Self {
                    host,
                    port,
                    listeners,
                };
            }
        }
    }

    fn was_reached(&self) -> bool {
        self.listeners.iter().any(|one| one.accept().is_ok())
    }
}

fn page(near: &[Near], udp: u16) -> String {
    let link = |to: String| format!("<link rel=preconnect href='{to}'>");
    let all = near.iter().flat_map(|Near { host, port, .. }| {
        ["http", "https"].map(|scheme| link(format!("{scheme}://{host}:{port}/")))
    });
    let links: String = all.chain([link(format!("{NAMED}/"))]).collect();
    format!(
        "<!doctype html>{links}<img src='http://127.0.0.1:{port}/'><script>
            fetch('http://localhost:{port}/').catch(() => {{}});
            fetch('{NAMED}/').catch(() => {{}});
            const link = document.createElement('a');
            [link.href, link.target] = ['{NAMED}/', '_blank'];
            link.click();
            const inside = document.createElement('iframe');
            inside.srcdoc = `{links}`;
            document.body.append(inside);
            const has = typeof RTCPeerConnection;
            if (has === 'function') {{
                const call = new RTCPeerConnection({{ iceServers: [{{ urls: 'stun:127.0.0.1:{udp}' }}] }});
                call.createDataChannel('x');
                call.createOffer().then((offer) => call.setLocalDescription(offer));
            }}
            parent.postMessage(`ran, WebRTC is ${{has}}`, '*');
        </script>",
        port = near[0].port,
    )
}

const HINTS: &str = "<!doctype html>
    <script>
        const link = document.createElement('a');
        [link.href, link.ping] = ['#', 'https://site.example/'];
        link.click();
        parent.postMessage(`ran, WebRTC is ${typeof RTCPeerConnection}`, '*');
    </script>";
const AROUND: &str = "<!doctype html><body><script>
    const tell = (words) => window.ipc.postMessage(words);
    addEventListener('message', ({ data }) => tell(data));
    const picture = new Image();
    picture.onload = () => tell('picture');
    picture.src = 'meh://page/picture';
    const frame = document.createElement('iframe');
    frame.sandbox = 'allow-scripts allow-forms';
    frame.src = 'meh-app://frame/';
    document.body.append(frame);
</script>";
const PICTURE: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'/>";

fn shows(reaches: Reaches, asks: &[&str], parent: &NeverShown, page: &str) -> WebView {
    let mut context = None;
    let inside = finishes(webview_sandbox::inside(reaches, &mut context));
    assert!(inside.is_closed);
    let told = Rc::new(RefCell::new(Vec::new()));
    let hears = told.clone();
    let hosts = Hosts {
        asks: asks.iter().map(|&domain| domain.into()).collect(),
        loads: vec![],
    };
    let page = page.to_owned();
    let view = inside
        .builder
        .with_custom_protocol("meh".into(), |_, request| {
            let (mime, body) = match request.uri().path() {
                "/" => ("text/html", AROUND),
                _ => ("image/svg+xml", PICTURE),
            };
            let answer = Response::builder().header("Content-Type", mime);
            answer.body(body.as_bytes().into()).unwrap()
        })
        .with_custom_protocol("meh-app".into(), move |_, _| {
            Response::builder()
                .header("Content-Type", "text/html")
                .header("Content-Security-Policy", policy(&hosts))
                .body(page.clone().into_bytes().into())
                .unwrap()
        })
        .with_ipc_handler(move |said| hears.borrow_mut().push(said.into_body()))
        .with_url("meh://page/")
        .build_as_child(parent)
        .unwrap();
    #[cfg(target_os = "linux")]
    webview_sandbox::close_ways_out(&view, &inside.rules.unwrap()).unwrap();
    for expected in ["picture", "ran, WebRTC is undefined"] {
        waits_for(expected, || {
            let told = told.borrow();
            told.iter().any(|one| one == expected).then_some(())
        });
    }
    view
}

fn reached(near: &[Near], udp: &UdpSocket) -> Vec<&'static str> {
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        turns();
    }
    let near = near.iter().filter(|one| one.was_reached());
    let mut reached: Vec<_> = near.map(|one| one.host).collect();
    reached.extend(udp.recv(&mut [0; 64]).is_ok().then_some("WebRTC"));
    reached
}

fn on_a_screen<T>(runs: impl FnOnce(&mut Command) -> T) -> T {
    let mut test = Command::new(std::env::current_exe().unwrap());
    #[cfg(target_os = "linux")]
    let _screen = {
        let (screen, display) = window::screen();
        test.env("DISPLAY", display)
            .env("DBUS_SESSION_BUS_ADDRESS", "disabled:");
        screen
    };
    runs(&mut test)
}

fn again_with_a_pretend_internet() {
    let site = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let at = site.local_addr().unwrap().to_string();
    let ends =
        on_a_screen(|test| {
            let test = test.env(INTERNET, at).stdin(Stdio::piped());
            let mut test = test.spawn().unwrap();
            let mut tells = test.stdin.take().unwrap();
            std::thread::spawn(move || {
                while site.accept().is_ok() && writeln!(tells, "reached").is_ok() {}
            });
            test.wait()
        });
    assert!(ends.unwrap().success());
}

fn a_page_that_crashed_says_so_and_loads_again() {
    const ADDRESS: &str = "meh://page/#a-key";
    let parent = never_shown();
    let told = Rc::new(RefCell::new(Vec::new()));
    let [hears, crashes] = [told.clone(), told.clone()];
    let mut context = None;
    let builder = finishes(webview_sandbox::inside(
        Reaches::WhatACardNames,
        &mut context,
    ))
    .builder
    .with_custom_protocol("meh".into(), |_, _| {
        let page = "<!doctype html><script>window.ipc.postMessage('ready')</script>";
        let answer = Response::builder().header("Content-Type", "text/html");
        answer.body(page.as_bytes().into()).unwrap()
    })
    .with_ipc_handler(move |said| hears.borrow_mut().push(said.into_body()))
    .with_url(ADDRESS);
    let crashed = move || crashes.borrow_mut().push("crashed".to_owned());
    let view = crashes::build(&parent, builder, crashed).unwrap();
    let hears = |all: &[&str]| waits_for(&all.join(", "), || (*told.borrow() == all).then_some(()));
    hears(&["ready"]);
    crashes_now(&view);
    hears(&["ready", "crashed"]);
    view.load_url(ADDRESS).unwrap();
    hears(&["ready", "crashed", "ready"]);
    close(view);
}

#[cfg(target_os = "macos")]
fn a_screen_reader_finds_the_page() {
    let shown = never_shown();
    let reader = window::ScreenReader::on(&shown);
    let mut context = None;
    let builder = finishes(webview_sandbox::inside(
        Reaches::WhatACardNames,
        &mut context,
    ))
    .builder;
    let view = builder.with_html("<button>Send</button>");
    let view = view.build_as_child(&shown).unwrap();
    waits_for("the page's accessible content", || {
        window::accessible_content(&view)
    });
    window::a_screen_reader_finds_the_page(&view, &shown, &reader);
}

fn a_page_only_gets_to_a_host_its_connector_named() {
    let (tell, site) = channel();
    std::thread::spawn(move || stdin().lines().try_for_each(|_| tell.send(())));
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_nonblocking(true).unwrap();
    let near = NEAR.map(Near::new);
    let page = page(&near, udp.local_addr().unwrap().port());
    let parent = never_shown();
    let shown_in = |fence: Reaches, asks: &[&str], page: &str| {
        let shown = shows(fence, asks, &parent, page);
        assert_eq!(reached(&near, &udp), [""; 0]);
        close(shown);
        site.try_iter().count() > 0
    };
    let reaches = |asks: &[&str]| shown_in(Reaches::WhatACardNames, asks, &page);
    assert!(!reaches(&[NAMED]), "nobody opened it");
    let gate = webview_sandbox::gates().open(vec![NAMED.to_owned()]);
    assert!(reaches(&[NAMED]), "its connector named it");
    let hinted = shown_in(Reaches::WhatACardNames, &[NAMED], HINTS);
    assert!(!hinted, "the rules let no hint out");
    assert!(!reaches(&[]), "only another page's connector named it");
    let of_an_extension = shown_in(Reaches::Nothing, &[NAMED], &page);
    assert!(!of_an_extension, "a card beside it named it");
    drop(gate);
    assert!(!reaches(&[NAMED]), "the page that named it is gone");
}
