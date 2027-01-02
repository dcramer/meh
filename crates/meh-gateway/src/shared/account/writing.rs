use super::{
    Asking, Asks, LONGEST, State, asking, is_the_one_it_was_drawn_by, refused, that_is_on, whole,
};
use crate::{Gateway, Result, View, shared::sign_ins};
use meh_daemon_common::mcp::Hidden;
use meh_link::{
    address::{self, LARGEST_ANSWER},
    api::extensions::{WriteToAccount, Written},
    shared::{State as Settings, ToolOwner},
};
use reqwest::{
    StatusCode,
    header::{ACCEPT, CONTENT_TYPE},
};
use serde_json::Value;
use tokio::time::timeout;
use url::Url;

fn is_agreed_to(settings: &Settings, asked: &WriteToAccount) -> Result<()> {
    if !that_is_on(settings, asked.extension)?.settings_write() {
        return Err(refused("it didn't say that it makes changes"));
    }
    is_the_one_it_was_drawn_by(settings, asked.extension, &asked.mark)
}

fn may_write(view: &View, asked: &WriteToAccount, at: &Url) -> Result<Asking> {
    is_agreed_to(&view.index().state, asked)?;
    let whose = (asked.extension, &*asked.drawn_for);
    asking(view, whose, Asks::ToWrite, at)
}

enum Sent {
    Never(String),
    Answered(StatusCode, Value),
    Lost(String),
}

async fn sends(
    Asking { http, keyed, .. }: &Asking,
    at: &Url,
    body: String,
    says: impl Fn(StatusCode),
) -> Sent {
    let host = at.host_str().unwrap_or_default();
    let ask = http
        .client()
        .post(at.clone())
        .header(ACCEPT, "application/json")
        .header(CONTENT_TYPE, "application/json")
        .body(body);
    let answer = match keyed.sends(ask).await {
        Ok(answer) => answer,
        Err(error) => {
            let never_arrived = error.is_connect();
            tracing::warn!("exception.message" = %error.without_url(), "couldn't write to an account");
            return match never_arrived {
                true => Sent::Never(format!("couldn't reach {host}")),
                false => Sent::Lost(format!("lost the connection to {host}")),
            };
        }
    };
    let status = answer.status();
    says(status);
    if status.is_server_error() {
        return Sent::Lost(format!("{host} answered {}", status.as_u16()));
    }
    let mut room = LARGEST_ANSWER;
    let bytes = whole(answer, host, &mut room, LARGEST_ANSWER).await;
    let read = bytes.map(|bytes| match bytes.is_empty() {
        true => Some(Value::Null),
        false => serde_json::from_slice(&bytes).ok(),
    });
    match read {
        Ok(Some(json)) => Sent::Answered(status, json),
        _ if !status.is_success() => Sent::Answered(status, Value::Null),
        Ok(None) => Sent::Lost(format!("{host} returned an unexpected response")),
        Err(why) => Sent::Lost(why.to_string()),
    }
}

pub async fn write(gateway: &Gateway, asked: WriteToAccount) -> Result<Written> {
    let url = &asked.url;
    let at = address::read(url).map_err(refused)?;
    let host = at.host_str().unwrap_or_default();
    let body = asked.body.to_string();
    if body.len() > WriteToAccount::LARGEST_BODY {
        let most = WriteToAccount::LARGEST_BODY / 1024;
        return Err(refused(format!("it can send {most} KB at most")));
    }
    let whose = ToolOwner::Extension(asked.extension);
    gateway.with(|core| {
        let mut view = core.view();
        is_agreed_to(&view.index().state, &asked)?;
        view.mine_mut::<State>().takes_its_place(&asked)
    })?;
    sign_ins::until_renewed(gateway, whose).await;
    let asking = gateway.with(|core| may_write(&core.view(), &asked, &at))?;
    let token = &asking.token;
    let says = |status| sign_ins::answered(gateway, whose, &token.value, status);
    let sent = timeout(LONGEST, sends(&asking, &at, body, says)).await;
    let sent = sent.unwrap_or_else(|_| Sent::Lost(format!("{host} took too long")));
    let sent = match (
        sent,
        gateway.with(|core| may_write(&core.view(), &asked, &at)),
    ) {
        (Sent::Answered(..), Err(why)) => Sent::Lost(why.to_string()),
        (sent, _) => sent,
    };
    match sent {
        Sent::Never(why) => Err(refused(why)),
        Sent::Lost(why) => Ok(Written::MayHaveWorked { why }),
        Sent::Answered(status, mut json) => {
            Hidden::new([], Some(token)).leave(&mut json);
            let status = status.as_u16();
            Ok(Written::Answered { status, json })
        }
    }
}

#[cfg(test)]
mod tests;
