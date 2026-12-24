#[cfg(target_os = "macos")]
#[path = "../src/fence.rs"]
#[expect(dead_code, unused_imports, reason = "the app has the rest")]
mod fence;

const NAME: &str = "a_page_only_gets_to_a_host_its_connector_named";

fn main() {
    let asked: Vec<_> = std::env::args().skip(1).collect();
    let has = |what: &str| asked.iter().any(|one| one == what);
    if has("--list") {
        if cfg!(target_os = "macos") && !has("--ignored") {
            println!("{NAME}: test");
        }
    } else {
        #[cfg(target_os = "macos")]
        if std::env::var_os(mac::INTERNET).is_some() {
            mac::a_page_only_gets_to_a_host_its_connector_named();
        } else {
            mac::again_with_a_pretend_internet();
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::fence;
    use meh_proto::content::frame::{Hosts, policy};
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_foundation::{NSDate, NSRunLoop};
    use raw_window_handle::{
        AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
    };
    use std::{
        cell::RefCell,
        io::{Write as _, stdin},
        net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, UdpSocket},
        pin::pin,
        process::{Command, Stdio},
        ptr::NonNull,
        rc::Rc,
        sync::mpsc::channel,
        task::{Context, Poll, Waker},
        time::{Duration, Instant},
    };
    use wry::{WebView, WebViewBuilder, http::Response};

    pub const INTERNET: &str = "MEH_PRETEND_INTERNET";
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

    struct Parent(NonNull<NSView>);

    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let handle = RawWindowHandle::AppKit(AppKitWindowHandle::new(self.0.cast()));
            Ok(unsafe { WindowHandle::borrow_raw(handle) })
        }
    }

    fn turns() {
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
    }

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

    fn shows(builder: WebViewBuilder<'_>, parent: &Parent, page: String) -> WebView {
        let told = Rc::new(RefCell::new(Vec::new()));
        let hears = told.clone();
        let hosts = Hosts {
            asks: vec![NAMED.into()],
            loads: vec![],
        };
        let view = builder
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

    pub fn again_with_a_pretend_internet() {
        let site = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut test = Command::new(std::env::current_exe().unwrap())
            .env(INTERNET, site.local_addr().unwrap().to_string())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut tells = test.stdin.take().unwrap();
        std::thread::spawn(
            move || {
                while site.accept().is_ok() && writeln!(tells, "reached").is_ok() {}
            },
        );
        assert!(test.wait().unwrap().success());
    }

    pub fn a_page_only_gets_to_a_host_its_connector_named() {
        let (tell, site) = channel();
        std::thread::spawn(move || stdin().lines().try_for_each(|_| tell.send(())));
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        udp.set_nonblocking(true).unwrap();
        let near = NEAR.map(Near::new);
        let page = page(&near, udp.local_addr().unwrap().port());
        let main = MainThreadMarker::new().unwrap();
        NSApplication::sharedApplication(main);
        let size = CGRect::new(CGPoint::new(0., 0.), CGSize::new(400., 300.));
        let never_shown = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(main),
                size,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                true,
            )
        };
        let view = never_shown.contentView().unwrap();
        let parent = Parent(NonNull::from(&*view));

        let mut context = None;
        let inside = finishes(fence::inside(&mut context));
        assert!(inside.is_closed);
        let shown = shows(inside.builder, &parent, page.clone());
        assert_eq!(reached(&near, &udp), [""; 0]);
        assert!(site.try_recv().is_err(), "nobody named it yet");
        drop(shown);

        fence::open_to(&[NAMED.to_owned()]);
        let inside = finishes(fence::inside(&mut context));
        let _shown = shows(inside.builder, &parent, page);
        waits_for("the host its connector named", || site.try_recv().ok());
        assert_eq!(reached(&near, &udp), [""; 0]);
    }
}
