use super::{
    Gateway, GatewayError, Result,
    github::GitHub,
    kept::{self, Kept, Source, Trouble},
};
use meh_link::api::AskOutside;
use meh_proto::{
    id::{DeviceId, ThreadId},
    known::Known,
    pr::github_repository,
};
use reqwest::{Method, Response};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use url::Url;

const GITHUB: &str = "api.github.com";
const LARGEST: usize = 2 * 1024 * 1024;
const MOST_HELD: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Page(String);

fn refused(why: impl Into<String>) -> Trouble {
    Trouble::Refused(why.into())
}

impl Page {
    fn of(url: &str, repository: Option<&str>) -> kept::Result<Self> {
        let url = Url::parse(url).map_err(|_| refused(format!("{url} isn't an address")))?;
        let is_plain = url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none();
        if !is_plain || url.host_str() != Some(GITHUB) {
            return Err(refused(format!("meh only asks https://{GITHUB} so far")));
        }
        let repository = repository.ok_or_else(|| refused("this project isn't on GitHub"))?;
        let path = url.path();
        let of_its = path.strip_prefix("/repos/").and_then(|rest| {
            let (its, rest) = rest.split_at_checked(repository.len())?;
            let is_whole = rest.is_empty() || rest.starts_with('/');
            (its.eq_ignore_ascii_case(repository) && is_whole).then_some(rest)
        });
        let hides_a_way_out = path.contains('%');
        if of_its.is_none() || hides_a_way_out {
            return Err(refused(format!(
                "it can only ask about {repository}, under /repos/{repository}"
            )));
        }
        let query = url.query().map(|query| format!("?{query}"));
        Ok(Self(format!("{path}{}", query.unwrap_or_default())))
    }
}

pub struct Outside(GitHub);

impl Outside {
    async fn each<T>(
        &self,
        pages: &[Page],
        method: Method,
        read: impl AsyncFn(Response) -> kept::Result<T>,
    ) -> BTreeMap<Page, kept::Result<T>> {
        let mut each = BTreeMap::new();
        for page in pages {
            let found = match self.0.page(method.clone(), &page.0).await {
                Ok(reply) => read(reply).await,
                Err(trouble) => Err(trouble),
            };
            each.insert(page.clone(), found);
        }
        each
    }
}

async fn whole(mut reply: Response) -> kept::Result<Arc<str>> {
    let mut all = vec![];
    while let Some(more) = reply
        .chunk()
        .await
        .map_err(|_| Trouble::Unreachable("GitHub"))?
    {
        all.extend_from_slice(&more);
        if all.len() > LARGEST {
            return Err(refused("that answer is too big. Ask for less at once"));
        }
    }
    let odd = || refused("GitHub didn't answer with JSON");
    serde_json::from_slice::<serde::de::IgnoredAny>(&all).map_err(|_| odd())?;
    String::from_utf8(all).map(Into::into).map_err(|_| odd())
}

fn mark(reply: &Response) -> String {
    let etag = reply.headers().get("etag");
    let etag = etag.and_then(|etag| etag.to_str().ok());
    etag.map_or_else(|| format!("at {}", crate::now_ms()), str::to_owned)
}

impl Source for Outside {
    type Key = Page;
    type Value = Arc<str>;

    async fn peek(&self, pages: &[Page]) -> kept::Result<BTreeMap<Page, kept::Result<String>>> {
        let marks = self.each(pages, Method::HEAD, async |reply| Ok(mark(&reply)));
        Ok(marks.await)
    }

    async fn read(&self, pages: &[Page]) -> kept::Result<BTreeMap<Page, kept::Result<Arc<str>>>> {
        Ok(self.each(pages, Method::GET, whole).await)
    }
}

pub struct Asked {
    pages: Kept<Outside>,
    recent: Mutex<VecDeque<(Page, usize)>>,
}

impl Asked {
    pub fn new(github: GitHub) -> Self {
        Self {
            pages: Kept::new(Outside(github), BTreeMap::new(), |_, _| {}),
            recent: Mutex::default(),
        }
    }

    pub fn is_broken(&self) -> bool {
        self.pages.is_broken() || self.recent.is_poisoned()
    }

    pub fn forget(&self) {
        self.recent.lock().unwrap().clear();
        self.pages.keep_only(&BTreeSet::new());
    }

    async fn get(&self, page: &Page, at_most: Duration) -> kept::Result<Known<Arc<str>>> {
        let known = self.pages.get(page, at_most).await?;
        let mut recent = self.recent.lock().unwrap();
        self.pages
            .keep_only(&used(&mut recent, page, known.is.len()));
        Ok(known)
    }
}

fn used(recent: &mut VecDeque<(Page, usize)>, page: &Page, size: usize) -> BTreeSet<Page> {
    recent.retain(|(had, _)| had != page);
    recent.push_front((page.clone(), size));
    let mut room = MOST_HELD;
    let fits = recent.iter().take_while(|(_, size)| {
        let left = room.checked_sub(*size);
        room = left.unwrap_or_default();
        left.is_some()
    });
    let fits = fits.count();
    recent.truncate(fits);
    recent.iter().map(|(page, _)| page.clone()).collect()
}

impl Gateway {
    pub async fn ask_outside(
        &self,
        device: DeviceId,
        thread: ThreadId,
        ask: &AskOutside,
    ) -> Result<Known<Value>> {
        let page = {
            let core = self.core();
            core.only_an_app(device)?;
            let listed = core.index.threads.get(&thread);
            let project = listed.ok_or(GatewayError::NoThread)?.project;
            let project = core.shared.state().projects.get(&project);
            let remote = project.and_then(|project| project.remote.as_deref());
            Page::of(&ask.url, remote.and_then(github_repository).as_deref())?
        };
        let known = self
            .0
            .asked
            .get(&page, Duration::from_secs(ask.at_most_s))
            .await?;
        let is = serde_json::from_str(&known.is)
            .map_err(|_| refused("GitHub didn't answer with JSON"))?;
        Ok(Known {
            is,
            as_of_ms: known.as_of_ms,
            trouble: known.trouble,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_projects_own_repository_can_be_asked_about() {
        let page = |url: &str| Page::of(url, Some("acme/api")).map(|page| page.0);
        let base = "https://api.github.com";
        for (path, asks) in [
            ("/repos/acme/api", "/repos/acme/api"),
            (
                "/repos/Acme/API/issues?state=open",
                "/repos/Acme/API/issues?state=open",
            ),
            ("/repos/acme/api/a/../issues", "/repos/acme/api/issues"),
        ] {
            assert_eq!(page(&format!("{base}{path}")), Ok(asks.to_owned()));
        }
        for path in [
            "/user",
            "/graphql",
            "/repos/acme/api-secret/issues",
            "/repos/acme/other/issues",
            "/repos/acme/api/../other",
            "/repos/acme/api/%2e%2e/other",
            "/repos/acme/api/..%2Fother",
            "//evil.example/repos/acme/api",
        ] {
            assert!(page(&format!("{base}{path}")).is_err(), "{path}");
        }
        for url in [
            "http://api.github.com/repos/acme/api",
            "https://api.github.com:8443/repos/acme/api",
            "https://me@api.github.com/repos/acme/api",
            "https://api.github.com.evil.example/repos/acme/api",
            "https://127.0.0.1/repos/acme/api",
            "file:///etc/passwd",
            "repos/acme/api",
        ] {
            assert!(page(url).is_err(), "{url}");
        }
        assert!(Page::of(&format!("{base}/repos/acme/api"), None).is_err());
    }

    #[test]
    fn what_was_asked_longest_ago_makes_room() {
        let page = |at: usize| Page(at.to_string());
        let mut recent = VecDeque::new();
        let third = MOST_HELD / 3;
        for at in 0..3 {
            assert_eq!(used(&mut recent, &page(at), third).len(), at + 1);
        }
        used(&mut recent, &page(0), third);
        let held = used(&mut recent, &page(3), third);
        assert_eq!(held, BTreeSet::from([page(2), page(0), page(3)]));
        assert!(used(&mut recent, &page(4), MOST_HELD + 1).is_empty());
    }
}
