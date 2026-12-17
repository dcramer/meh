use meh_client::frames;
use std::{
    collections::BTreeSet,
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
};
use wry::{WebContext, WebViewBuilder};

const NOWHERE: u16 = 9;
const LONGEST_REQUEST: usize = 8 * 1024;
const PATIENCE: Duration = Duration::from_secs(10);
const NO_CALLS: &str = "delete window.RTCPeerConnection; delete window.webkitRTCPeerConnection;";

type Domains = Arc<Mutex<BTreeSet<String>>>;

struct Fence {
    port: u16,
    open_to: Domains,
}

static FENCE: LazyLock<Fence> = LazyLock::new(|| {
    let open_to = Domains::default();
    let port = raise(open_to.clone()).unwrap_or_else(|error| {
        tracing::error!("exception.message" = %error, "pages in a conversation have no network");
        NOWHERE
    });
    Fence { port, open_to }
});

pub fn open_to(domains: &[String]) {
    if let Ok(mut open_to) = FENCE.open_to.lock() {
        open_to.extend(domains.iter().cloned());
    }
}

pub fn inside(context: &mut Option<WebContext>) -> WebViewBuilder<'_> {
    let builder = builder(folder::of_pages(FENCE.port), context);
    let builder = builder.with_initialization_script_for_main_only(NO_CALLS, false);
    closed(builder, FENCE.port)
}

pub fn outside(context: &mut Option<WebContext>) -> WebViewBuilder<'_> {
    builder(folder::of_preview(), context)
}

fn builder(folder: Option<PathBuf>, context: &mut Option<WebContext>) -> WebViewBuilder<'_> {
    *context = folder.map(|folder| WebContext::new(Some(folder)));
    match context {
        Some(context) => WebViewBuilder::new_with_web_context(context),
        None => WebViewBuilder::new(),
    }
}

#[cfg(windows)]
fn closed(builder: WebViewBuilder<'_>, port: u16) -> WebViewBuilder<'_> {
    use wry::WebViewBuilderExtWindows as _;
    builder.with_additional_browser_args(browser_args(port))
}

#[cfg(target_os = "linux")]
fn closed(builder: WebViewBuilder<'_>, port: u16) -> WebViewBuilder<'_> {
    builder.with_proxy_config(wry::ProxyConfig::Http(wry::ProxyEndpoint {
        host: Ipv4Addr::LOCALHOST.to_string(),
        port: port.to_string(),
    }))
}

#[cfg(target_os = "macos")]
fn closed(builder: WebViewBuilder<'_>, _: u16) -> WebViewBuilder<'_> {
    builder
}

#[cfg(any(windows, test))]
fn browser_args(port: u16) -> String {
    [
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
        "--autoplay-policy=no-user-gesture-required",
        "--webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE 127.0.0.1\"",
        &format!("--proxy-server=http://127.0.0.1:{port}"),
    ]
    .join(" ")
}

fn raise(open_to: Domains) -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("fence".into())
        .spawn(move || runtime.block_on(watch(listener, open_to)))?;
    Ok(port)
}

async fn watch(listener: std::net::TcpListener, open_to: Domains) {
    let Ok(listener) = TcpListener::from_std(listener) else {
        return;
    };
    loop {
        match listener.accept().await {
            Ok((page, _)) => drop(tokio::spawn(pass(page, open_to.clone()))),
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn pass(mut page: TcpStream, open_to: Domains) -> std::io::Result<()> {
    let asked = tokio::time::timeout(PATIENCE, request(&mut page)).await??;
    let to = destination(&asked).filter(|(host, port)| {
        open_to
            .lock()
            .is_ok_and(|open_to| open_to.iter().any(|at| frames::reaches(at, host, *port)))
    });
    let Some((host, port)) = to else {
        return page
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
    };
    let reached = tokio::time::timeout(PATIENCE, TcpStream::connect((host, port))).await;
    let Ok(Ok(mut site)) = reached else {
        return page
            .write_all(
                b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
    };
    page.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?;
    copy_bidirectional(&mut page, &mut site).await?;
    Ok(())
}

async fn request(page: &mut TcpStream) -> std::io::Result<String> {
    let mut read = vec![];
    while !read.ends_with(b"\r\n\r\n") {
        if read.len() >= LONGEST_REQUEST || page.read_buf(&mut read).await? == 0 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    Ok(String::from_utf8_lossy(&read).into_owned())
}

fn destination(request: &str) -> Option<(&str, u16)> {
    let (host, port) = request
        .strip_prefix("CONNECT ")?
        .split(' ')
        .next()?
        .rsplit_once(':')?;
    Some((host, port.parse().ok()?))
}

#[cfg(windows)]
pub mod folder {
    use std::path::{Path, PathBuf};

    fn ours() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA").map(|data| Path::new(&data).join("meh"))
    }

    pub fn of_preview() -> Option<PathBuf> {
        Some(ours()?.join("web"))
    }

    pub fn of_pages(port: u16) -> Option<PathBuf> {
        Some(ours()?.join("pages").join(port.to_string()))
    }

    pub fn tidy() {
        let Some(pages) = ours().map(|ours| ours.join("pages")) else {
            return;
        };
        for old in std::fs::read_dir(pages).into_iter().flatten().flatten() {
            let old = old.path();
            let unused = old.with_extension("old");
            if std::fs::rename(&old, &unused).is_ok() {
                let _ = std::fs::remove_dir_all(unused);
            }
        }
    }
}

#[cfg(not(windows))]
mod folder {
    use std::path::PathBuf;

    pub fn of_preview() -> Option<PathBuf> {
        None
    }

    pub fn of_pages(_: u16) -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        prelude::v1::test,
    };

    fn ask(port: u16, request: &str) -> (std::net::TcpStream, String) {
        let mut page = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        page.set_read_timeout(Some(PATIENCE)).unwrap();
        page.write_all(request.as_bytes()).unwrap();
        let mut said = [0; 256];
        let read = page.read(&mut said).unwrap();
        let said = String::from_utf8_lossy(&said[..read]).into_owned();
        (page, said)
    }

    #[test]
    fn a_page_only_gets_to_what_its_connector_named() {
        let site = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = site.local_addr().unwrap().port();
        let open_to = Domains::default();
        let port = raise(open_to.clone()).unwrap();
        let request = format!("CONNECT 127.0.0.1:{at} HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(ask(port, &request).1.starts_with("HTTP/1.1 403"));

        open_to
            .lock()
            .unwrap()
            .insert(format!("https://127.0.0.1:{at}"));
        let (mut page, said) = ask(port, &request);
        assert!(said.starts_with("HTTP/1.1 200"), "{said}");
        let (mut reached, _) = site.accept().unwrap();
        page.write_all(b"hello").unwrap();
        let mut heard = [0; 5];
        reached.read_exact(&mut heard).unwrap();
        assert_eq!(&heard, b"hello");

        for other in [
            "CONNECT evil.dev:443 HTTP/1.1\r\n\r\n",
            &format!("GET http://127.0.0.1:{at}/ HTTP/1.1\r\n\r\n"),
            "CONNECT nonsense HTTP/1.1\r\n\r\n",
        ] {
            assert!(ask(port, other).1.starts_with("HTTP/1.1 403"), "{other}");
        }
    }

    #[test]
    fn the_browser_has_no_way_around_it() {
        let args = browser_args(7000);
        assert!(args.contains("--proxy-server=http://127.0.0.1:7000"));
        assert!(args.contains("disable_non_proxied_udp"));
        assert!(args.contains("MAP * ~NOTFOUND"));
    }
}
