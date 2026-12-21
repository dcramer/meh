#[cfg(test)]
mod tests;

use super::State as Mine;
use crate::gateway::{
    Gateway, Result, View,
    shared::{
        access::Caller,
        github::{is_off, refused, whose},
        sign_ins,
        trouble::Trouble,
    },
};
use meh_link::{
    api::{
        GitHub as Account, Hidden,
        connectors::{FinishSignIn, SignOut, StartSignIn},
        github::{
            FinishGitHubSignIn, GitHubSignInStarted, SignOutOfGitHub, SignedOutOfGitHub,
            StartGitHubSignIn,
        },
    },
    shared::{GITHUB, State},
};
use meh_proto::extension::Kept;

pub(super) fn is_used(view: &mut View) {
    let settings = &view.index().state;
    let token = match settings.github_is_off() {
        true => Err(is_off()),
        false => sign_ins::token(settings, view.secrets(), whose())
            .map(Hidden)
            .ok_or_else(|| why_not(view)),
    };
    let is_new = view.mine::<Mine>().in_use.as_ref() != Some(&token);
    let has_one = token.is_ok();
    if is_new {
        view.github().use_token(token.clone());
        view.mine_mut::<Mine>().in_use = Some(token);
    } else if has_one && !view.github().is_signed_in() {
        sign_ins::was_refused(view, whose());
    }
}

fn why_not(view: &View) -> Trouble {
    let its = sign_ins::of(view, whose());
    match its.filter(|its| !its.is_over) {
        None => Trouble::SignedOut("GitHub"),
        Some(_) if can_sign_in(&view.index().state) => Trouble::Unreachable("GitHub"),
        Some(_) => refused("This build of meh can't sign in to GitHub"),
    }
}

fn can_sign_in(settings: &State) -> bool {
    let kept = settings.extensions.get(GITHUB);
    let account = kept.and_then(Kept::account);
    account.is_some_and(|account| account.can_sign_in())
}

pub(super) fn account(view: &View) -> Account {
    let settings = &view.index().state;
    if settings.github_is_off() {
        return Account {
            cannot_sign_in: true,
            ..Account::default()
        };
    }
    let its = sign_ins::of(view, whose());
    Account {
        is_over: its.as_ref().is_some_and(|its| its.is_over),
        who: its.and_then(|its| its.who),
        cannot_sign_in: !can_sign_in(settings),
    }
}

pub async fn start(
    gateway: Gateway,
    caller: Caller,
    asked: StartGitHubSignIn,
) -> Result<GitHubSignInStarted> {
    let asked = StartSignIn {
        connector: whose(),
        redirect: asked.redirect,
    };
    let started = sign_ins::start(gateway, caller, asked).await?;
    Ok(GitHubSignInStarted { url: started.url })
}

pub async fn finish(gateway: Gateway, caller: Caller, asked: FinishGitHubSignIn) -> Result<()> {
    let asked = FinishSignIn {
        connector: whose(),
        back: asked.back,
    };
    sign_ins::finish(gateway, caller, asked, |_, _, _| ()).await
}

pub async fn sign_out(
    gateway: Gateway,
    caller: Caller,
    _: SignOutOfGitHub,
) -> Result<SignedOutOfGitHub> {
    let connector = whose();
    let left = sign_ins::sign_out(gateway, caller, SignOut { connector }).await?;
    Ok(SignedOutOfGitHub {
        may_still_be_live: left.may_still_be_live,
    })
}
