use super::{
    destination::{Sender, Trouble},
    follow, key,
    turn::{About, Turn},
    wire::Packer,
};
use crate::{
    Gateway, GatewayError, Keep, Result, Step, View,
    base::secrets::{Given, SecretId},
    now_ms,
    shared::{
        access::Caller,
        account::{self, refused},
        api::Routes,
    },
};
use meh_link::{
    api::{
        exports::{EndDestination, Picked, RemoveExport, SendThreadsTo, SetExport, TryExport},
        usage::{Ended, TurnUsed},
    },
    rpc::{RpcError, RpcErrorKind},
    shared::{self, setting::Setting},
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, ModelChoice, TurnEnd, Usage},
    extension::ExtensionId,
    id::{ClickId, MessageId, ProfileId, ProjectId, ThreadId},
};
use reqwest::header::HeaderValue;

pub fn routes() -> Routes {
    Routes::default()
        .on(set_export)
        .on(remove_export)
        .on(try_export)
        .on(send_threads_to)
        .on(end_destination)
}

pub(super) async fn set_export(gateway: Gateway, caller: Caller, asked: SetExport) -> Result<()> {
    let refuses = |why: &str| Err(refused(why));
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let had = step.settings().export.clone();
            step.set(&asked)?;
            let is = step.settings().export.clone();
            let header = is.as_ref().and_then(|is| is.to.header());
            let typed = asked.key.as_ref().map(|key| key.0.trim());
            match typed.filter(|key| !key.is_empty()) {
                Some(key) if header.is_some() => {
                    if HeaderValue::from_str(key).is_err() {
                        return refuses("That key has something in it that can't be sent.");
                    }
                    let given = Some(Given::ByYou);
                    step.secrets()
                        .set(&SecretId::Export, key.to_owned(), given)?;
                    step.log("set the key it sends threads with".to_owned());
                }
                Some(_) => return refuses("Say which header that key goes in."),
                None if header.is_some() => {
                    let goes_to = |export: &Option<meh_link::shared::Export>| {
                        export.as_ref().and_then(|export| export.to.host())
                    };
                    let is_the_same = goes_to(&had) == goes_to(&is);
                    let name = SecretId::Export.to_string();
                    if !is_the_same || !step.has_secret(&name) {
                        return refuses("Paste the key that goes in that header.");
                    }
                }
                None => {}
            }
            Ok(())
        })?;
        chose(&mut core.view(), None);
        Ok(())
    })
}

fn chose(view: &mut View, click: Option<ClickId>) {
    account::chooses(view, click);
    starts_again(view);
}

fn starts_again(view: &mut View) {
    follow(view);
    view.work(|work| work.again(&key()));
}

pub(super) async fn remove_export(gateway: Gateway, by: Caller, asked: RemoveExport) -> Result<()> {
    ends_sending(&gateway, &by, &asked, asked.click, |_| Ok(()))
}

pub(super) async fn end_destination(
    gateway: Gateway,
    by: Caller,
    asked: EndDestination,
) -> Result<()> {
    ends_sending(&gateway, &by, &asked, asked.click, |step| {
        account::is_still(step.settings(), asked.extension, &asked.drawn_for)
    })
}

pub fn ends_sending(
    gateway: &Gateway,
    by: &Caller,
    asked: &impl Setting,
    click: Option<ClickId>,
    along: impl FnOnce(&mut Step) -> Result<()>,
) -> Result<()> {
    gateway.with(|core| {
        account::may_choose(&core.view(), click)?;
        core.act(by, Keep::ForSure, |step| {
            along(step)?;
            step.set(asked)
        })?;
        chose(&mut core.view(), click);
        Ok(())
    })
}

fn may_say_where(settings: &shared::State, id: ExtensionId, drawn_for: &str) -> Result<()> {
    if !account::that_is_on(settings, id)?.exports_threads() {
        return Err(refused("it didn't say that it chooses where threads go"));
    }
    account::is_still(settings, id, drawn_for)
}

pub(super) async fn send_threads_to(
    gateway: Gateway,
    by: Caller,
    asked: SendThreadsTo,
) -> Result<()> {
    begins_sending(gateway, by, asked, |_| Ok(())).await
}

pub async fn begins_sending(
    gateway: Gateway,
    by: Caller,
    asked: SendThreadsTo,
    along: impl FnOnce(&mut Step) -> Result<()>,
) -> Result<()> {
    Picked::check(&asked.label, &asked.value)?;
    let SendThreadsTo {
        extension,
        drawn_for,
        url,
        pointer,
        label,
        value,
        click,
    } = asked;
    let choice = gateway.with(|core| {
        let mut view = core.view();
        may_say_where(&view.index().state, extension, &drawn_for)?;
        account::may_choose(&view, click)?;
        Result::Ok(account::chooses(&mut view, click))
    })?;
    let answer = account::read_one_page(&gateway, extension, &drawn_for, &url).await?;
    let dsn = Picked::found_at(&pointer, &answer);
    let picked = Picked {
        extension,
        label,
        value,
        dsn,
    };
    gateway.with(|core| {
        choice.still_counts(&core.view())?;
        core.act(&by, Keep::ForSure, |step| {
            may_say_where(step.settings(), extension, &drawn_for)?;
            along(step)?;
            step.set(&picked)
        })?;
        starts_again(&mut core.view());
        Ok(())
    })
}

pub(super) async fn try_export(gateway: Gateway, _: Caller, _: TryExport) -> Result<()> {
    let (sender, device, user_id, user_name) = gateway.with(|core| {
        let view = core.view();
        let device = view.index().state.device_name(view.own());
        (
            Sender::now(&view),
            device,
            super::user_id(&view),
            super::user_name(&view),
        )
    });
    let said = |trouble| {
        let (Trouble::ForNow { why, .. } | Trouble::WithThis(why)) = trouble;
        GatewayError::Worker(why.into())
    };
    let nowhere = || RpcError::new(RpcErrorKind::Gone, "Say where threads go first.");
    let sender = sender.ok_or_else(nowhere)?.map_err(said)?;
    let mut packer = Packer::new(sender.dialect, &device);
    let full = packer.takes(a_test(now_ms(), user_id, user_name));
    for pack in full.into_iter().chain(packer.packs()) {
        sender.post(pack).await.map_err(said)?;
    }
    gateway.with(|core| core.view().work(|work| work.again(&key())));
    Ok(())
}

fn a_test(
    now_ms: u64,
    user_id: Option<String>,
    user_name: Option<String>,
) -> Vec<super::span::Span> {
    let began_ms = now_ms.saturating_sub(1000);
    let usage = Usage {
        input: 1,
        output: 1,
        ..Usage::default()
    };
    let about = About {
        used: TurnUsed {
            number: 0,
            thread: ThreadId::made_at(now_ms),
            parent: None,
            seq: 4,
            target: ProjectId::made_at(now_ms).into(),
            profile: ProfileId::made_at(now_ms),
            choice: ModelChoice {
                model: "test".into(),
                effort: None,
            },
            began_ms,
            ended_ms: now_ms,
            end: Ended::Finished,
            usage: usage.into(),
            by_itself: false,
            rests: vec![],
            pull_request: None,
            did: None,
            made: None,
        },
        agent: "meh",
        provider: "meh",
        project: None,
        title: "A test from meh".into(),
        user_id,
        user_name,
    };
    let mut turn = Turn::new(about, 1, None);
    let id = MessageId::made_at(now_ms);
    let kinds = [
        EventKind::UserMessage {
            id,
            content: vec![Block::text("Does this arrive?")],
            device: None,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        },
        EventKind::TurnStarted,
        EventKind::AgentMessage {
            id,
            content: vec![Block::text("Yes. meh can send your threads here.")],
        },
        EventKind::turn_finished(TurnEnd::Finished, usage),
    ];
    for (seq, kind) in (1..).zip(kinds) {
        let at_ms = if seq < 3 { began_ms } else { now_ms };
        turn.saw(&Event { seq, at_ms, kind });
    }
    turn.ends()
}
