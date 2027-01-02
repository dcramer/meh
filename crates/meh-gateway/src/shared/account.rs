mod clicks;
mod pages;
#[cfg(test)]
mod tests;
mod writing;

pub use clicks::{State, begins, chooses, may_choose};
pub use writing::write;

use super::sign_ins;
use crate::{Gateway, GatewayError, Result, View};
use meh_daemon_common::mcp::{Hidden, Token};
use meh_link::{
    address::{self, LARGEST_ANSWER, is_usual},
    api::extensions::{AccountAnswer, AccountUser, GetAccountUser, ReadAccount},
    scoped_http::{OriginBoundClient, ScopedHttpClient},
    shared::{State as Settings, ToolOwner, setting::CantSet},
};
use meh_proto::extension::{Account, ExtensionId, Ours, ours_in};
use reqwest::{
    Response,
    header::{ACCEPT, AUTHORIZATION},
};
use serde_json::Value;
use std::time::Duration;
use tokio::time::timeout;
use url::Url;

const LONGEST: Duration = Duration::from_secs(30);
const MOST_REQUESTS: u32 = 20;

pub fn refused(why: impl Into<String>) -> GatewayError {
    GatewayError::Worker(why.into().into())
}

pub fn changed_meanwhile() -> GatewayError {
    refused("that has changed. Review it and try again")
}

pub fn that_is_on(settings: &Settings, id: ExtensionId) -> Result<Ours> {
    let kept = settings.extensions.get(id.as_str());
    let kept = kept.ok_or(CantSet::Gone("extension"))?;
    if !settings.has_on(id.as_str()) {
        return Err(refused("it was removed"));
    }
    ours_in(&kept.manifest).map_err(refused)
}

fn is_the_one_it_was_drawn_by(settings: &Settings, id: ExtensionId, mark: &str) -> Result<()> {
    let kept = settings.extensions.get(id.as_str());
    match kept.is_some_and(|kept| kept.mark == mark) {
        true => Ok(()),
        false => Err(changed_meanwhile()),
    }
}

pub fn is_still(settings: &Settings, id: ExtensionId, drawn_for: &str) -> Result<()> {
    match settings.drawn_for(id) {
        Some(now) if now == drawn_for => Ok(()),
        Some(_) => Err(changed_meanwhile()),
        None => Err(refused("sign in again")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    ToRead,
    ToWrite,
}

struct Asking {
    http: ScopedHttpClient,
    keyed: OriginBoundClient,
    token: Token,
}

fn account_it_reads(ours: &Ours) -> Result<&Account> {
    let reads = ours.reads_its_account();
    let account = ours.account.as_ref().filter(|_| reads);
    account.ok_or_else(|| refused("nothing in it reads an account"))
}

fn asking(
    view: &View,
    (id, drawn_for): (ExtensionId, &str),
    asks: Asks,
    at: &Url,
) -> Result<Asking> {
    view.still_works()?;
    let settings = &view.index().state;
    let ours = that_is_on(settings, id)?;
    let account = account_it_reads(&ours)?;
    let host = at.host_str().unwrap_or_default();
    let kept = settings.extensions.get(id.as_str());
    let server = kept.and_then(|kept| kept.service.as_ref());
    let server = match asks {
        Asks::ToRead => ours.keeps_reads_from(server, at.as_str()),
        Asks::ToWrite => server,
    };
    let word = account.may_go_to((host, is_usual(at)), server);
    let word = word.map_err(refused)?;
    is_still(settings, id, drawn_for)?;
    let value = sign_ins::token(settings, view.secrets(), ToolOwner::Extension(id));
    let value = value.ok_or_else(|| refused("sign in again"))?;
    let http = sign_ins::guarded(view).map_err(refused)?;
    let word = word.to_owned();
    let token = Token { word, value };
    let keyed = http.with(at, [(AUTHORIZATION, token.header())]);
    Ok(Asking {
        keyed: keyed.map_err(|_| refused("sign in again"))?,
        http,
        token,
    })
}

pub async fn read(gateway: &Gateway, asked: ReadAccount) -> Result<AccountAnswer> {
    let url = &asked.url;
    let at = address::read(url).map_err(refused)?;
    let host = at.host_str().unwrap_or_default().to_owned();
    let within = Duration::from_millis(asked.within_ms).min(LONGEST);
    let mut requests = 0;
    let read = timeout(within, all_pages(gateway, &asked, at, &mut requests)).await;
    let read = read.unwrap_or_else(|_| Err(refused(format!("{host} took too long"))));
    let (status, json, failed) = match read {
        Ok((status, json)) => (status, json, None),
        Err(why) if requests == 0 => return Err(why),
        Err(why) => (0, Value::Null, Some(why.to_string())),
    };
    Ok(AccountAnswer {
        status,
        json,
        requests,
        failed,
    })
}

pub fn user(view: &View, asked: &GetAccountUser) -> Result<AccountUser> {
    let settings = &view.index().state;
    account_it_reads(&that_is_on(settings, asked.extension)?)?;
    is_still(settings, asked.extension, &asked.drawn_for)?;
    let user_id = sign_ins::user_id(view, asked.extension.into());
    Ok(AccountUser { user_id })
}

async fn all_pages(
    gateway: &Gateway,
    asked: &ReadAccount,
    mut at: Url,
    requests: &mut u32,
) -> Result<(u16, Value)> {
    let ReadAccount {
        extension,
        drawn_for,
        most_requests,
        max_pages,
        ..
    } = asked;
    if *max_pages == Some(0) {
        return Err(refused("max_pages must be at least 1"));
    }
    let host = at.host_str().unwrap_or_default().to_owned();
    let limit = (*most_requests).clamp(1, MOST_REQUESTS);
    let mut so_far = vec![];
    let mut room = LARGEST_ANSWER;
    let mut look = async |at: &Url| page(gateway, *extension, drawn_for, at, &mut room).await;
    while *requests < limit {
        *requests += 1;
        let Page { status, json, next } = look(&at).await?;
        match json {
            Value::Array(more) => so_far.extend(more),
            other => return Ok((status, other)),
        }
        if max_pages.is_some_and(|n| *requests >= n) {
            return Ok((status, Value::Array(so_far)));
        }
        let Some(next) = next else {
            return Ok((status, Value::Array(so_far)));
        };
        at = next;
    }
    Err(refused(format!("{host} has more than meh reads at once")))
}

struct Page {
    status: u16,
    json: Value,
    next: Option<Url>,
}

async fn page(
    gateway: &Gateway,
    id: ExtensionId,
    drawn_for: &str,
    at: &Url,
    room: &mut usize,
) -> Result<Page> {
    sign_ins::until_renewed(gateway, id.into()).await;
    let its = gateway.with(|core| asking(&core.view(), (id, drawn_for), Asks::ToRead, at))?;
    let Asking { http, keyed, token } = its;
    let host = at.host_str().unwrap_or_default();
    let hidden = Hidden::new([], Some(&token));
    let asked = http.client().get(at.clone());
    let asked = asked.header(ACCEPT, "application/json");
    let answer = keyed.sends(asked).await.map_err(|error| {
        tracing::warn!("exception.message" = %error.without_url(), "couldn't read an account");
        refused(format!("couldn't reach {host}"))
    })?;
    let status = answer.status();
    sign_ins::answered(gateway, id.into(), &token.value, status);
    if !status.is_success() {
        return Ok(Page {
            status: status.as_u16(),
            json: Value::Null,
            next: None,
        });
    }
    let next = pages::next(answer.headers(), at);
    let bytes = whole(answer, host, room, LARGEST_ANSWER).await?;
    let json = serde_json::from_slice(&bytes);
    let mut json = json.map_err(|_| refused(format!("{host} returned an unexpected response")))?;
    hidden.leave(&mut json);
    gateway.with(|core| asking(&core.view(), (id, drawn_for), Asks::ToRead, at).map(drop))?;
    Ok(Page {
        status: status.as_u16(),
        json,
        next,
    })
}

pub async fn whole(
    mut answer: Response,
    host: &str,
    room: &mut usize,
    most: usize,
) -> Result<Vec<u8>> {
    let mut all = vec![];
    let lost = |_| refused(format!("lost the connection to {host}"));
    while let Some(chunk) = answer.chunk().await.map_err(lost)? {
        let left = room.checked_sub(chunk.len());
        *room = left.ok_or_else(|| refused(address::answered_more_than(host, most)))?;
        all.extend_from_slice(&chunk);
    }
    Ok(all)
}

pub async fn read_one_page(
    gateway: &Gateway,
    id: ExtensionId,
    drawn_for: &str,
    url: &str,
) -> Result<Value> {
    let at = address::read(url).map_err(refused)?;
    let host = at.host_str().unwrap_or_default();
    let mut room = LARGEST_ANSWER;
    let page = timeout(LONGEST, page(gateway, id, drawn_for, &at, &mut room)).await;
    let page = page.map_err(|_| refused(format!("{host} took too long")))??;
    match page.status {
        200..300 => Ok(page.json),
        status => Err(refused(format!("{host} returned HTTP {status}"))),
    }
}
