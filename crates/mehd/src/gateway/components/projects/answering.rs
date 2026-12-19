use super::saying::{confirm, follow, refuse, to_look_up};
use crate::gateway::{Gateway, Keep, Result, shared::access::Caller};
use meh_link::api::{
    Scope,
    projects::{ConfirmRepository, RefuseRepository},
};

pub(super) async fn confirm_repository(
    gateway: Gateway,
    caller: Caller,
    asked: ConfirmRepository,
) -> Result<()> {
    let (github, names) = gateway.with(|core| {
        let view = core.view();
        (view.github().clone(), to_look_up(&view, &asked))
    });
    if github.token().is_some() {
        github.learn_names(&names).await?;
    }
    let caller = gateway.lets_in(caller.device(), &[Scope::Admin])?;
    gateway.with(|core| {
        let now_called = |name: &str| github.now_called(name);
        let answer = core.act(&caller, Keep::ForSure, |step| {
            confirm(step, &asked, &now_called)
        });
        follow(&mut core.view());
        answer
    })
}

pub(super) async fn refuse_repository(
    gateway: Gateway,
    caller: Caller,
    asked: RefuseRepository,
) -> Result<()> {
    gateway.with(|core| {
        let github = core.view().github().clone();
        let now_called = |name: &str| github.now_called(name);
        core.act(&caller, Keep::ForSure, |step| {
            refuse(step, &asked, &now_called)
        })?;
        follow(&mut core.view());
        Ok(())
    })
}
