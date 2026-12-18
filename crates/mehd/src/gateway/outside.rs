use super::{
    Gateway, GatewayError, Result,
    asked::{LARGEST, refused, too_big},
    github::GitHub,
    kept::{self, Source, Trouble},
};
use meh_link::{api::AskOutside, popular::service_name, shared::State};
use meh_proto::{
    extension::{By, GITHUB, mark, may_in},
    id::{DeviceId, ThreadId},
    known::Known,
};
use reqwest::{Method, Response};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Page(String);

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

pub fn agreed(state: &State, by: &By, is_trying: bool, to: &str) -> kept::Result<()> {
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
    if may.asks(to) {
        Ok(())
    } else {
        let name = service_name(to);
        Err(refused(format!("nobody agreed that it may use {name}")))
    }
}

pub struct Outside(GitHub);

impl Outside {
    pub fn new(github: GitHub) -> Self {
        Self(github)
    }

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
            return Err(too_big());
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

impl Gateway {
    pub(super) fn agreed_to_ask(
        &self,
        device: DeviceId,
        thread: ThreadId,
        by: Option<&By>,
        to: &str,
    ) -> Result<()> {
        let by = by.ok_or_else(|| refused("this needs a newer meh on this computer"))?;
        let core = self.core();
        core.only_an_app(device)?;
        let listed = core.index.threads.get(&thread);
        let listed = listed.ok_or(GatewayError::NoThread)?;
        let is_trying = listed.summary.trying.is_some();
        Ok(agreed(core.shared.state(), by, is_trying, to)?)
    }

    pub async fn ask_outside(
        &self,
        device: DeviceId,
        thread: ThreadId,
        ask: &AskOutside,
    ) -> Result<Known<Value>> {
        self.agreed_to_ask(device, thread, ask.by.as_ref(), GITHUB)?;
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
        assert_eq!(agreed(&state, &by("own:a", &asks), false, GITHUB), Ok(()));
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
            assert!(agreed(&state, &wrong, true, GITHUB).is_err(), "{wrong:?}");
        }
        let tried = By {
            tried: true,
            ..by("own:a", &edited)
        };
        assert_eq!(agreed(&state, &tried, true, GITHUB), Ok(()));
        assert!(agreed(&state, &tried, false, GITHUB).is_err());
        state.extensions_off.insert("own:a".into());
        assert!(agreed(&state, &by("own:a", &asks), false, GITHUB).is_err());
    }
}
