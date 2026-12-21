use super::{
    Asking, LARGEST, LONGEST, State, asking, is_the_one_it_was_drawn_by, refused, that_is_on, whole,
};
use crate::{
    connectors::calling::Calling,
    gateway::{Gateway, Result, View, shared::sign_ins},
    mcp::{Hidden, Refusal},
};
use meh_link::{
    api::{
        calls::Did,
        extensions::{WriteToAccount, Written},
    },
    shared::{State as Settings, Whose},
};
use reqwest::{
    StatusCode,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE},
};
use serde_json::{Value, json};
use tokio::time::timeout;
use url::Url;

fn is_agreed_to(settings: &Settings, asked: &WriteToAccount) -> Result<()> {
    if !that_is_on(settings, asked.extension)?.settings_writes {
        return Err(refused("it didn't say that it makes changes"));
    }
    is_the_one_it_was_drawn_by(settings, asked.extension, &asked.mark)
}

fn may_write(view: &View, asked: &WriteToAccount, at: &Url) -> Result<Asking> {
    is_agreed_to(&view.index().state, asked)?;
    asking(view, asked.extension, &asked.drawn_for, at)
}

enum Sent {
    Never(String),
    Answered(StatusCode, Value),
    Lost(String),
}

async fn sends(Asking { http, token }: &Asking, at: &Url, body: String) -> Sent {
    let host = at.host_str().unwrap_or_default();
    let ask = http
        .post(at.clone())
        .header(ACCEPT, "application/json")
        .header(CONTENT_TYPE, "application/json")
        .header(AUTHORIZATION, token.header())
        .body(body);
    let answer = match ask.send().await {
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
    if status.is_server_error() {
        return Sent::Lost(format!("{host} answered {}", status.as_u16()));
    }
    let mut room = LARGEST;
    let bytes = whole(answer, host, &mut room).await;
    let read = bytes.map(|bytes| match bytes.is_empty() {
        true => Some(Value::Null),
        false => serde_json::from_slice(&bytes).ok(),
    });
    match read {
        Ok(Some(json)) => Sent::Answered(status, json),
        _ if !status.is_success() => Sent::Answered(status, Value::Null),
        Ok(None) => Sent::Lost(format!("{host} answered with something else")),
        Err(why) => Sent::Lost(why.to_string()),
    }
}

pub async fn write(
    gateway: &Gateway,
    asked: WriteToAccount,
    keeps: impl Fn(&Did),
) -> Result<Written> {
    let url = &asked.url;
    let at = Url::parse(url).map_err(|_| refused(format!("{url} isn't an address")))?;
    let host = at.host_str().unwrap_or_default();
    let body = asked.body.to_string();
    if body.len() > WriteToAccount::LARGEST_BODY {
        let most = WriteToAccount::LARGEST_BODY / 1024;
        return Err(refused(format!("it can send {most} KB at most")));
    }
    let whose = Whose::Extension(asked.extension);
    gateway.with(|core| {
        let mut view = core.view();
        is_agreed_to(&view.index().state, &asked)?;
        view.mine_mut::<State>().takes_its_place(&asked)
    })?;
    sign_ins::renew_if_over(gateway, whose).await;
    let asking = gateway.with(|core| may_write(&core.view(), &asked, &at))?;
    let token = &asking.token;
    let hidden = Hidden::new([], Some(token));
    let named = json!({"name": format!("POST {host}{}", at.path())});
    let calling = Calling::begins(&named, hidden, keeps);
    let sent = timeout(LONGEST, sends(&asking, &at, body)).await;
    let sent = sent.unwrap_or_else(|_| Sent::Lost(format!("{host} took too long")));
    if matches!(sent, Sent::Answered(StatusCode::UNAUTHORIZED, _)) {
        gateway.with(|core| sign_ins::wasnt_let_in(&mut core.view(), whose, &token.value));
    }
    let sent = match (
        sent,
        gateway.with(|core| may_write(&core.view(), &asked, &at)),
    ) {
        (Sent::Answered(..), Err(why)) => Sent::Lost(why.to_string()),
        (sent, _) => sent,
    };
    let answer = match &sent {
        Sent::Answered(status, _) if !status.is_success() => {
            Err(format!("It answered {}", status.as_u16()))
        }
        Sent::Answered(..) => Ok(Value::Null),
        Sent::Never(why) | Sent::Lost(why) => Err(why.clone()),
    };
    let hidden = Hidden::new([], Some(token));
    calling.ends(&answer.map_err(Refusal::from));
    match sent {
        Sent::Never(why) => Err(refused(why)),
        Sent::Lost(why) => Ok(Written::MayHaveWorked { why }),
        Sent::Answered(status, mut json) => {
            hidden.leave(&mut json);
            let status = status.as_u16();
            Ok(Written::Answered { status, json })
        }
    }
}

#[cfg(test)]
mod tests;
