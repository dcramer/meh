use crate::frames;
use meh_link::names::{Names, Unreached};
use std::{
    collections::BTreeSet,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

pub const ONLY_NAMES: &str = include_str!("fence/only_names.json");
const NOWHERE: u16 = 9;
const LONGEST_REQUEST: usize = 8 * 1024;
const PATIENCE: Duration = Duration::from_secs(10);
const FORBIDDEN: &[u8] =
    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
const UNREACHED: &[u8] =
    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

type Domains = Arc<Mutex<BTreeSet<String>>>;

pub struct Fence {
    port: u16,
    open_to: Domains,
    names: Names,
    _down: Option<oneshot::Sender<()>>,
}

impl Fence {
    pub fn raise() -> Self {
        Self::raise_by(Names::here())
    }

    fn raise_by(names: Names) -> Self {
        let open_to = Domains::default();
        let (port, down) = match raise(open_to.clone(), names.clone()) {
            Ok((port, down)) => (port, Some(down)),
            Err(error) => {
                meh_telemetry::report!(error, "pages in a conversation have no network");
                (NOWHERE, None)
            }
        };
        Self {
            port,
            open_to,
            names,
            _down: down,
        }
    }

    pub fn raise_again(&mut self) {
        let open_to = std::mem::take(&mut *self.domains());
        *self = Self::raise_by(self.names.clone());
        self.domains().extend(open_to);
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn open_to(&self, domains: &[String]) {
        self.domains().extend(domains.iter().cloned());
    }

    fn domains(&self) -> std::sync::MutexGuard<'_, BTreeSet<String>> {
        self.open_to
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn raise(open_to: Domains, names: Names) -> std::io::Result<(u16, oneshot::Sender<()>)> {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (down, gone) = oneshot::channel();
    std::thread::Builder::new()
        .name("fence".into())
        .spawn(move || {
            runtime.block_on(async {
                tokio::select! {
                    () = watch(listener, open_to, names) => {}
                    _ = gone => {}
                }
            });
        })?;
    Ok((port, down))
}

async fn watch(listener: std::net::TcpListener, open_to: Domains, names: Names) {
    let Ok(listener) = TcpListener::from_std(listener) else {
        return;
    };
    loop {
        match listener.accept().await {
            Ok((page, _)) => drop(tokio::spawn(pass(page, open_to.clone(), names.clone()))),
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn pass(mut page: TcpStream, open_to: Domains, names: Names) -> std::io::Result<()> {
    let asked = tokio::time::timeout(PATIENCE, request(&mut page)).await??;
    let to = destination(&asked).filter(|(host, port)| {
        open_to
            .lock()
            .is_ok_and(|open_to| open_to.iter().any(|at| frames::reaches(at, host, *port)))
    });
    let Some((host, port)) = to else {
        return page.write_all(FORBIDDEN).await;
    };
    let mut site = match tokio::time::timeout(PATIENCE, names.reaches(host, port)).await {
        Ok(Ok(site)) => site,
        Ok(Err(Unreached::NotPublic)) => return page.write_all(FORBIDDEN).await,
        Ok(Err(Unreached::Failed(_))) | Err(_) => return page.write_all(UNREACHED).await,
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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::names::LookUp;
    use std::io::{Read, Write};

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
    fn no_hint_gets_out_whatever_the_rules_before_it_let_out() {
        let rules: Vec<serde_json::Value> = serde_json::from_str(ONLY_NAMES).unwrap();
        let hints = serde_json::json!({
            "trigger": { "url-filter": "^https?:", "resource-type": ["ping"] },
            "action": { "type": "block" },
        });
        assert_eq!(rules.last(), Some(&hints));
        assert_eq!(rules[0]["trigger"]["url-filter"], ".*");
        assert_eq!(rules[0]["action"]["type"], "block");
    }

    #[test]
    fn a_page_only_gets_to_what_its_connector_named() {
        let site = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = site.local_addr().unwrap();
        let fence = Fence::raise_by(Names::pretend(at));
        let port = fence.port();
        let request = "CONNECT site.dev:443 HTTP/1.1\r\nHost: x\r\n\r\n";
        assert!(ask(port, request).1.starts_with("HTTP/1.1 403"));

        fence.open_to(&["https://site.dev".to_owned()]);
        let (mut page, said) = ask(port, request);
        assert!(said.starts_with("HTTP/1.1 200"), "{said}");
        let (mut reached, _) = site.accept().unwrap();
        page.write_all(b"hello").unwrap();
        let mut heard = [0; 5];
        reached.read_exact(&mut heard).unwrap();
        assert_eq!(&heard, b"hello");

        for other in [
            "CONNECT evil.dev:443 HTTP/1.1\r\n\r\n",
            "GET http://site.dev/ HTTP/1.1\r\n\r\n",
            "CONNECT nonsense HTTP/1.1\r\n\r\n",
        ] {
            assert!(ask(port, other).1.starts_with("HTTP/1.1 403"), "{other}");
        }
    }

    #[test]
    fn a_page_never_gets_to_what_is_on_your_own_network() {
        let site = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = site.local_addr().unwrap();
        let home: LookUp = Arc::new(move |_| Box::pin(async move { Ok(vec![at.ip()]) }));
        let fence = Fence::raise_by(Names::of(home, |_| false, None));
        fence.open_to(&[format!("https://nas.site.dev:{}", at.port())]);
        let request = format!("CONNECT nas.site.dev:{} HTTP/1.1\r\n\r\n", at.port());
        let said = ask(fence.port(), &request).1;
        assert!(said.starts_with("HTTP/1.1 403"), "{said}");
    }

    #[tokio::test]
    async fn raised_again_it_is_somewhere_else_and_open_to_the_same() {
        let site = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = site.local_addr().unwrap();
        let mut fence = Fence::raise_by(Names::pretend(at));
        let before = fence.port();
        fence.open_to(&["https://site.dev".to_owned()]);
        fence.raise_again();
        let request = "CONNECT site.dev:443 HTTP/1.1\r\n\r\n";
        assert!(ask(fence.port(), request).1.starts_with("HTTP/1.1 200"));
        let listens = async || TcpStream::connect((Ipv4Addr::LOCALHOST, before)).await;
        meh_testing::until(listens, Result::is_err)
            .await
            .unwrap_err();
    }
}
