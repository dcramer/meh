use super::{
    Gateway, GatewayError, Result,
    github::GitHub,
    kept::{self, Kept, Source, Trouble},
};
use meh_link::{api::AskOutside, shared::State};
use meh_proto::{
    extension::{By, GITHUB, mark, may_in},
    id::{DeviceId, ThreadId},
    known::Known,
};
use reqwest::{Method, Response};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use url::Url;

const LARGEST: usize = 2 * 1024 * 1024;
const MOST_HELD: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Page(String);

fn refused(why: impl Into<String>) -> Trouble {
    Trouble::Refused(why.into())
}

impl Page {
    fn of(url: &str) -> kept::Result<Self> {
        let url = Url::parse(url).map_err(|_| refused(format!("{url} isn't an address")))?;
        let is_plain = url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none();
        if !is_plain || url.host_str() != Some(GITHUB) {
            return Err(refused(format!("meh only asks https://{GITHUB} so far")));
        }
        let query = url.query().map(|query| format!("?{query}"));
        Ok(Self(format!("{}{}", url.path(), query.unwrap_or_default())))
    }
}

fn agreed(state: &State, by: &By, is_trying: bool) -> kept::Result<()> {
    if by.tried {
        let why = "nobody is trying that extension any more";
        return if is_trying { Ok(()) } else { Err(refused(why)) };
    }
    let kept = state.extensions.get(&by.id);
    let kept = kept.filter(|_| !state.extensions_off.contains(&by.id));
    let kept = kept.ok_or_else(|| refused("that extension is off, or was removed"))?;
    if mark(&kept.manifest, &kept.code) != by.mark {
        return Err(refused("that extension was replaced"));
    }
    let may = may_in(&kept.manifest).map_err(refused)?;
    if may.asks(GITHUB) {
        Ok(())
    } else {
        Err(refused("nobody agreed that it may use GitHub"))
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

fn stamp(reply: &Response) -> String {
    let etag = reply.headers().get("etag");
    let etag = etag.and_then(|etag| etag.to_str().ok());
    etag.map_or_else(|| format!("at {}", crate::now_ms()), str::to_owned)
}

impl Source for Outside {
    type Key = Page;
    type Value = Arc<str>;

    async fn peek(&self, pages: &[Page]) -> kept::Result<BTreeMap<Page, kept::Result<String>>> {
        let marks = self.each(pages, Method::HEAD, async |reply| Ok(stamp(&reply)));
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
        let by = ask.by.as_ref();
        let by = by.ok_or_else(|| refused("this needs a newer meh on this computer"))?;
        {
            let core = self.core();
            core.only_an_app(device)?;
            let listed = core.index.threads.get(&thread);
            let is_trying = listed
                .ok_or(GatewayError::NoThread)?
                .summary
                .trying
                .is_some();
            agreed(core.shared.state(), by, is_trying)?;
        }
        let page = Page::of(&ask.url)?;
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
    use meh_link::shared::Package;
    use serde_json::json;

    #[test]
    fn only_github_can_be_asked() {
        let page = |url: &str| Page::of(url).map(|page| page.0);
        let issues = "/repos/acme/api/issues?state=open";
        assert_eq!(
            page(&format!("https://api.github.com{issues}")),
            Ok(issues.to_owned())
        );
        for url in [
            "http://api.github.com/user",
            "https://api.github.com:8443/user",
            "https://me@api.github.com/user",
            "https://api.github.com.evil.example/user",
            "https://127.0.0.1/user",
            "file:///etc/passwd",
            "user",
        ] {
            assert!(page(url).is_err(), "{url}");
        }
    }

    #[test]
    fn it_asks_only_as_what_was_agreed_to() {
        let package = |may: Value| Package {
            manifest: json!({"extensions": {"tools.meh": {"may": may}}})
                .to_string()
                .into(),
            code: "1".into(),
        };
        let by = |id: &str, package: &Package| By {
            id: id.to_owned(),
            mark: mark(&package.manifest, &package.code),
            tried: false,
        };
        let (asks, says) = (
            package(json!({"ask": [GITHUB]})),
            package(json!({"say": true})),
        );
        let mut state = State::default();
        state.extensions.insert("own:a".into(), asks.clone());
        state.extensions.insert("own:b".into(), says.clone());
        assert_eq!(agreed(&state, &by("own:a", &asks), false), Ok(()));
        let edited = Package {
            code: "2".into(),
            ..asks.clone()
        };
        for wrong in [
            by("own:b", &says),
            by("own:b", &asks),
            by("own:a", &edited),
            by("own:c", &asks),
            by("changes", &asks),
        ] {
            assert!(agreed(&state, &wrong, true).is_err(), "{wrong:?}");
        }
        let tried = By {
            tried: true,
            ..by("own:a", &edited)
        };
        assert_eq!(agreed(&state, &tried, true), Ok(()));
        assert!(agreed(&state, &tried, false).is_err());
        state.extensions_off.insert("own:a".into());
        assert!(agreed(&state, &by("own:a", &asks), false).is_err());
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
