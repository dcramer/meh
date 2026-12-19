mod nat64;

use super::{
    drawing::{Drawn, Found, draw},
    page::{HEAD_ENDS, icons_named, is_short},
};
use crate::gateway::kept::{self, Source, Trouble};
use meh_link::{
    listen::{is_nearby, is_public},
    popular, pretend, tls,
};
use reqwest::{
    Client, ClientBuilder, Response, StatusCode,
    dns::{Addrs, Name, Resolve, Resolving},
    header::LOCATION,
    redirect::Policy,
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::sync::Mutex;
use tracing::field::Empty;
use url::{Host, Url};

const CONNECTS_WITHIN: Duration = Duration::from_secs(5);
const TAKES_AT_MOST: Duration = Duration::from_secs(10);
const REDIRECTS: usize = 4;
const LARGEST_ICON: usize = 512 * 1024;
const LARGEST_PAGE: usize = 256 * 1024;
const GOOD_SIDE: u32 = 32;
const AGENT: &str = "Mozilla/5.0 (compatible; icons/1.0)";
const ENCRYPTED: u16 = 443;
const PROXIES: [&str; 4] = ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"];
const FOR_A_SERVICE: [&str; 3] = ["mcp.", "api.", "www."];

pub const REFUSED: Trouble = Trouble::Limited("the site");
const UNREACHABLE: Trouble = Trouble::Unreachable("the site");

type Looking = Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>;
type LookUp = Arc<dyn Fn(String) -> Looking + Send + Sync>;

#[derive(Clone)]
struct Names {
    look_up: LookUp,
    is_nearby: fn(IpAddr) -> bool,
    pretend: Option<SocketAddr>,
}

#[derive(Debug, thiserror::Error)]
#[error("that name leads to no public address")]
struct NotPublic;

impl Names {
    fn lets(&self, address: SocketAddr) -> bool {
        let (ip, port) = (address.ip(), address.port());
        Some(address) == self.pretend || port == ENCRYPTED && is_public(ip) && !(self.is_nearby)(ip)
    }

    async fn leave_translated(&self, found: &mut Vec<IpAddr>) {
        if !found.iter().any(IpAddr::is_ipv6) {
            return;
        }
        let Ok(answers) = (self.look_up)(nat64::ASKED.to_owned()).await else {
            return found.retain(IpAddr::is_ipv4);
        };
        let prefixes = nat64::prefixes(&answers);
        found.retain(|address| match address {
            IpAddr::V4(_) => true,
            IpAddr::V6(v6) => {
                let mut real = prefixes.iter().filter_map(|prefix| prefix.translates(*v6));
                real.all(|v4| is_public(v4.into()))
            }
        });
    }
}

impl Resolve for Names {
    fn resolve(&self, name: Name) -> Resolving {
        let (names, found) = (self.clone(), (self.look_up)(name.as_str().to_owned()));
        Box::pin(async move {
            let port = names.pretend.map_or(ENCRYPTED, |at| at.port());
            let mut found = found.await?;
            names.leave_translated(&mut found).await;
            let all = found.into_iter();
            let all = all.map(|address| SocketAddr::new(address, port));
            let safe: Vec<_> = all.filter(|address| names.lets(*address)).collect();
            if safe.is_empty() {
                return Err(NotPublic.into());
            }
            Ok(Box::new(safe.into_iter()) as Addrs)
        })
    }
}

fn may_ask(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host(), Some(Host::Domain(_)))
        && is_short(url)
}

struct Internet {
    client: Client,
    names: Names,
}

impl Internet {
    fn new(builder: ClientBuilder, names: Names) -> reqwest::Result<Self> {
        let client = builder
            .dns_resolver(names.clone())
            .no_proxy()
            .https_only(true)
            .redirect(Policy::none())
            .referer(false)
            .user_agent(AGENT)
            .connect_timeout(CONNECTS_WITHIN)
            .pool_max_idle_per_host(0)
            .build()?;
        Ok(Self { client, names })
    }
}

#[derive(Clone)]
pub struct Web {
    internet: Option<Arc<Internet>>,
    working: Arc<Mutex<()>>,
}

fn is_behind_a_proxy(env: impl Fn(&str) -> Option<OsString>) -> bool {
    let is_set = |name| env(name).is_some_and(|proxy| !proxy.is_empty());
    PROXIES.into_iter().any(is_set)
}

async fn addresses_of(name: String) -> io::Result<Vec<IpAddr>> {
    let found = tokio::net::lookup_host((name, ENCRYPTED)).await?;
    Ok(found.map(|address| address.ip()).collect())
}

impl Web {
    pub fn usual() -> Self {
        match pretend::icons() {
            Some(at) => Self::pretend(at, tls::internet_checked_here()),
            None if is_behind_a_proxy(|name| std::env::var_os(name)) => Self::nowhere(),
            None => {
                let look_up: LookUp = Arc::new(|name| Box::pin(addresses_of(name)));
                let names = Names {
                    look_up,
                    is_nearby,
                    pretend: None,
                };
                Self::with(tls::internet_checked_here(), names)
            }
        }
    }

    pub fn nowhere() -> Self {
        Self::on(None)
    }

    pub fn pretend(at: SocketAddr, builder: ClientBuilder) -> Self {
        let look_up: LookUp = Arc::new(move |_| Box::pin(async move { Ok(vec![at.ip()]) }));
        let names = Names {
            look_up,
            is_nearby,
            pretend: Some(at),
        };
        Self::with(builder, names)
    }

    fn with(builder: ClientBuilder, names: Names) -> Self {
        let made = Internet::new(builder, names);
        if let Err(error) = &made {
            meh_telemetry::report!(error, "couldn't get ready to ask for icons");
        }
        Self::on(made.ok())
    }

    fn on(internet: Option<Internet>) -> Self {
        Self {
            internet: internet.map(Arc::new),
            working: Arc::default(),
        }
    }

    pub fn asks_nobody(&self) -> bool {
        self.internet.is_none()
    }

    #[tracing::instrument(name = "icon.find", skip_all, fields(meh.found = Empty, meh.requests = Empty))]
    async fn icon_of(&self, site: &str) -> kept::Result<Option<Drawn>> {
        let internet = self.internet.as_ref().ok_or(UNREACHABLE)?;
        let mut look = Look {
            internet,
            working: &self.working,
            is_listed: popular::whose(site).is_some(),
            best: None,
            has_answered: false,
            was_refused: false,
            requests: 0,
        };
        let finished = tokio::time::timeout(TAKES_AT_MOST, look.at(site)).await;
        let span = tracing::Span::current();
        span.record("meh.requests", look.requests);
        span.record("meh.found", look.best.is_some());
        match look.best {
            Some(best) => Ok(Some(best.drawn)),
            None if finished.is_err() => Err(UNREACHABLE),
            None if look.was_refused => Err(REFUSED),
            None if look.has_answered => Ok(None),
            None => Err(UNREACHABLE),
        }
    }
}

impl Source for Web {
    type Key = String;
    type Value = Option<Drawn>;

    async fn peek(&self, sites: &[String]) -> kept::Result<BTreeMap<String, kept::Result<String>>> {
        let now = format!("at {}", crate::now_ms());
        let marks = sites.iter().map(|site| (site.clone(), Ok(now.clone())));
        Ok(marks.collect())
    }

    async fn read(
        &self,
        sites: &[String],
    ) -> kept::Result<BTreeMap<String, kept::Result<Option<Drawn>>>> {
        let mut found = BTreeMap::new();
        for site in sites {
            found.insert(site.clone(), self.icon_of(site).await);
        }
        Ok(found)
    }
}

struct Look<'a> {
    internet: &'a Internet,
    working: &'a Arc<Mutex<()>>,
    is_listed: bool,
    best: Option<Found>,
    has_answered: bool,
    was_refused: bool,
    requests: u32,
}

struct Page {
    at: Url,
    bytes: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
enum Wanted {
    Icon,
    Head,
}

fn hosts(site: &str) -> impl Iterator<Item = &str> {
    let mut prefixes = FOR_A_SERVICE.into_iter();
    let parent = prefixes.find_map(|prefix| site.strip_prefix(prefix));
    let parent = parent.filter(|rest| rest.contains('.'));
    std::iter::once(site).chain(parent)
}

async fn alone<T: Send + 'static>(
    working: &Arc<Mutex<()>>,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let alone = working.clone().lock_owned().await;
    let done = meh_telemetry::blocking(move || {
        let _alone = alone;
        work()
    });
    done.await.ok()
}

impl Look<'_> {
    async fn at(&mut self, site: &str) {
        for host in hosts(site) {
            let Some(home) = Url::parse(&format!("https://{host}/")).ok() else {
                continue;
            };
            self.at_home(home).await;
            if self.best.is_some() {
                return;
            }
        }
    }

    async fn at_home(&mut self, home: Url) {
        if let Ok(usual) = home.join("/favicon.ico") {
            self.try_icon(usual).await;
        }
        if self.is_good() {
            return;
        }
        let Some(page) = self.get(home, Wanted::Head).await else {
            return;
        };
        let read = move || icons_named(&String::from_utf8_lossy(&page.bytes), &page.at);
        for icon in alone(self.working, read).await.unwrap_or_default() {
            self.try_icon(icon).await;
            if self.is_good() {
                return;
            }
        }
    }

    fn is_good(&self) -> bool {
        self.best.as_ref().is_some_and(|it| it.side >= GOOD_SIDE)
    }

    async fn try_icon(&mut self, at: Url) {
        let Some(page) = self.get(at, Wanted::Icon).await else {
            return;
        };
        let drawn = alone(self.working, move || draw(&page.bytes)).await;
        let Some(found) = drawn.flatten() else {
            return;
        };
        let is_better = |best: &Found| found.side > best.side;
        if self.best.as_ref().is_none_or(is_better) {
            self.best = Some(found);
        }
    }

    fn may_show_from(&self, at: &Url) -> bool {
        self.is_listed
            || at
                .host_str()
                .is_some_and(|host| popular::whose(host).is_none())
    }

    async fn get(&mut self, mut at: Url, wanted: Wanted) -> Option<Page> {
        for _ in 0..=REDIRECTS {
            let reply = self.ask(at).await?;
            match sends_on_to(&reply) {
                Some(next) => at = next,
                None => return self.read(reply, wanted).await,
            }
        }
        None
    }

    async fn ask(&mut self, at: Url) -> Option<Response> {
        if !may_ask(&at) || !self.may_show_from(&at) {
            return None;
        }
        self.requests += 1;
        let reply = self.internet.client.get(at).send().await.ok()?;
        let from = reply.remote_addr()?;
        let is_fine = self.internet.names.lets(from);
        self.has_answered |= is_fine;
        is_fine.then_some(reply)
    }

    async fn read(&mut self, mut reply: Response, wanted: Wanted) -> Option<Page> {
        let status = reply.status();
        self.was_refused |= status.is_server_error()
            || matches!(
                status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
            );
        if !status.is_success() {
            return None;
        }
        let bytes = body(&mut reply, wanted).await?;
        let at = reply.url().clone();
        Some(Page { at, bytes })
    }
}

fn sends_on_to(reply: &Response) -> Option<Url> {
    let to = reply.headers().get(LOCATION)?;
    let to = str::from_utf8(to.as_bytes()).ok()?;
    let is_a_redirect = matches!(reply.status().as_u16(), 301 | 302 | 303 | 307 | 308);
    is_a_redirect.then(|| reply.url().join(to).ok())?
}

async fn body(reply: &mut Response, wanted: Wanted) -> Option<Vec<u8>> {
    let at_most = match wanted {
        Wanted::Icon => LARGEST_ICON,
        Wanted::Head => LARGEST_PAGE,
    };
    if wanted == Wanted::Icon && reply.content_length() > Some(at_most as u64) {
        return None;
    }
    let mut bytes = vec![];
    while let Some(chunk) = reply.chunk().await.ok()? {
        let from = bytes.len().saturating_sub(HEAD_ENDS.len());
        bytes.extend_from_slice(&chunk);
        match wanted {
            Wanted::Icon if bytes.len() > at_most => return None,
            Wanted::Icon => {}
            Wanted::Head => {
                let mut parts = bytes[from..].windows(HEAD_ENDS.len());
                if parts.any(|part| part.eq_ignore_ascii_case(HEAD_ENDS)) {
                    break;
                }
                if bytes.len() >= at_most {
                    bytes.truncate(at_most);
                    break;
                }
            }
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests;
