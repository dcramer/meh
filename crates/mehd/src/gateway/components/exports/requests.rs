use super::{
    destination::{Sender, Trouble},
    follow, key,
    turn::{About, Turn},
    wire::{From, Packer},
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result,
        base::secrets::{Given, SecretId},
        shared::{access::Caller, api::Routes, settings},
    },
    now_ms,
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        exports::{RemoveExport, SetExport, TryExport},
        usage::{Ended, TurnUsed},
    },
    release::VERSION,
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, ModelChoice, TurnEnd, Usage},
    id::{MessageId, ProfileId, ProjectId, ThreadId},
};
use reqwest::header::HeaderValue;

pub fn routes() -> Routes {
    Routes::default()
        .on(set_export)
        .on(settings::set::<RemoveExport>)
        .on(try_export)
}

pub(super) async fn set_export(gateway: Gateway, caller: Caller, asked: SetExport) -> Result<()> {
    let refuses = |why: &str| Err(GatewayError::Worker(why.to_owned().into()));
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
        let mut view = core.view();
        follow(&mut view);
        view.work(|work| work.again(&key()));
        Ok(())
    })
}

pub(super) async fn try_export(gateway: Gateway, _: Caller, _: TryExport) -> Result<()> {
    let (sender, device) = gateway.with(|core| {
        let view = core.view();
        let device = view.index().state.device_name(view.own());
        (Sender::now(&view), device)
    });
    let said = |trouble| {
        let (Trouble::ForNow { why, .. } | Trouble::WithThis(why)) = trouble;
        GatewayError::Worker(why.into())
    };
    let nowhere = || Failure::new(FailureKind::Gone, "Say where threads go first.");
    let sender = sender.ok_or_else(nowhere)?.map_err(said)?;
    let from = From {
        version: VERSION,
        device: &device,
    };
    let mut packer = Packer::new(sender.dialect, &from);
    let full = packer.takes(a_test(now_ms()));
    for pack in full.into_iter().chain(packer.packs()) {
        sender.post(pack).await.map_err(said)?;
    }
    gateway.with(|core| core.view().work(|work| work.again(&key())));
    Ok(())
}

fn a_test(now_ms: u64) -> Vec<super::span::Span> {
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
            project: ProjectId::made_at(now_ms),
            profile: ProfileId::made_at(now_ms),
            choice: ModelChoice {
                model: "test".into(),
                effort: None,
            },
            began_ms,
            ended_ms: now_ms,
            end: Ended::Finished,
            usage: usage.into(),
        },
        agent: "meh",
        provider: "meh",
        project: None,
        title: "A test from meh".into(),
    };
    let mut turn = Turn::new(about, 1);
    let id = MessageId::made_at(now_ms);
    let kinds = [
        EventKind::UserMessage {
            id,
            content: vec![Block::text("Does this arrive?")],
            device: None,
            queued: false,
            from: None,
        },
        EventKind::TurnStarted,
        EventKind::AgentMessage {
            id,
            content: vec![Block::text("Yes. meh can send your threads here.")],
        },
        EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: usage.into(),
        },
    ];
    for (seq, kind) in (1..).zip(kinds) {
        let at_ms = if seq < 3 { began_ms } else { now_ms };
        turn.saw(&Event { seq, at_ms, kind });
    }
    turn.ends()
}
