use super::{
    drawing::{Drawn, Found, draw},
    page::{HEAD_ENDS, icons_named, is_short},
    whose,
};
use crate::{
    gateway::shared::trouble::{self, Trouble},
    internet::Internet,
};
use meh_link::address::is_usual;
use reqwest::{
    Response, StatusCode,
    header::{LOCATION, USER_AGENT},
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tracing::field::Empty;
use url::Url;

const TAKES_AT_MOST: Duration = Duration::from_secs(10);
const REDIRECTS: usize = 4;
const LARGEST_ICON: usize = 512 * 1024;
const LARGEST_PAGE: usize = 256 * 1024;
const GOOD_SIDE: u32 = 32;
const AGENT: &str = "Mozilla/5.0 (compatible; icons/1.0)";
const FOR_A_SERVICE: [&str; 3] = ["mcp.", "api.", "www."];

const REFUSED: Trouble = Trouble::Limited("the site");
const UNREACHABLE: Trouble = Trouble::Unreachable("the site");

#[derive(Clone, Debug)]
pub struct Web {
    internet: Internet,
    working: Arc<Mutex<()>>,
}

impl PartialEq for Web {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Default for Web {
    fn default() -> Self {
        Self::on(Internet::nowhere())
    }
}

impl Web {
    pub fn on(internet: Internet) -> Self {
        Self {
            internet,
            working: Arc::default(),
        }
    }

    pub fn asks_nobody(&self) -> bool {
        !self.internet.looks_names_up_itself()
    }

    #[tracing::instrument(name = "icon.find", skip_all, fields(meh.found = Empty, meh.requests = Empty))]
    pub async fn icon_of(&self, site: &str) -> trouble::Result<Option<Drawn>> {
        if self.asks_nobody() {
            return Err(UNREACHABLE);
        }
        let mut look = Look {
            internet: &self.internet,
            working: &self.working,
            is_listed: whose(site).is_some(),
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
        self.is_listed || at.host_str().is_some_and(|host| whose(host).is_none())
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
        if !is_usual(&at) || !is_short(&at) || !self.may_show_from(&at) {
            return None;
        }
        self.requests += 1;
        let asking = self.internet.client()?.get(at);
        let reply = asking.header(USER_AGENT, AGENT).send().await.ok()?;
        let from = reply.remote_addr()?;
        let is_fine = self.internet.lets(from);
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
