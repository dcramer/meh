use super::{
    may_remove, may_settle, may_suspend, pairing, replace,
    signing_in::{make_challenge, sign_in},
};
use crate::{
    gateway::{
        Gateway, Keep, Result, View, While,
        base::log,
        shared::{access::Caller, api::Routes},
    },
    now_ms,
};
use meh_link::{
    api::{
        Hidden,
        members::{
            FinishPairing, GetLog, Leave, Log, MakeCode, NewCode, PairingFinished, PairingStarted,
            RemoveDevice, ReplaceDevice, ResumeDevice, SettleQuestion, StartPairing, SuspendDevice,
            TypeCode,
        },
    },
    pairing::Code,
};

pub fn routes() -> Routes {
    Routes::default()
        .open(start_pairing)
        .open(finish_pairing)
        .open(make_challenge)
        .open(sign_in)
        .on(make_code)
        .on(type_code)
        .on(get_log)
        .on(suspend_device)
        .on(resume_device)
        .on(settle_question)
        .on(remove_device)
        .on(replace_device)
        .on(leave)
}

pub async fn start_pairing(gateway: Gateway, asked: StartPairing) -> Result<PairingStarted> {
    gateway.with(|core| pairing::start(&mut core.view(), &asked, now_ms()))
}

pub async fn finish_pairing(gateway: Gateway, asked: FinishPairing) -> Result<PairingFinished> {
    let device = asked.introduction.id;
    gateway.with(|core| {
        let tried = pairing::tried(&mut core.view(), &asked.pairing)?;
        let during = While::ItsTheGateway;
        core.save_by(Some(device), during, Keep::ForSure, |step| {
            pairing::finish(step, tried, asked)
        })
    })
}

fn asks_for_a_code<T>(
    gateway: &Gateway,
    caller: &Caller,
    opens: impl FnOnce(&mut View) -> T,
) -> Result<T> {
    gateway.with(|core| {
        core.act(caller, Keep::Soon, |step| {
            step.beyond_doubt(caller)?;
            step.log_anyway("asked to add a device".into());
            Ok(())
        })?;
        Ok(opens(&mut core.view()))
    })
}

pub async fn make_code(gateway: Gateway, caller: Caller, asked: MakeCode) -> Result<NewCode> {
    let by = Some(caller.device());
    asks_for_a_code(&gateway, &caller, |view| {
        pairing::make(view, by, asked.kind, now_ms())
    })
}

pub async fn type_code(gateway: Gateway, caller: Caller, asked: TypeCode) -> Result<()> {
    let Hidden(code) = asked.code;
    let code: Code = code.parse()?;
    asks_for_a_code(&gateway, &caller, |view| {
        pairing::takes(view, caller.device(), code, now_ms());
    })
}

pub async fn get_log(gateway: Gateway, _: Caller, asked: GetLog) -> Result<Log> {
    const USUAL: u32 = 200;
    const MOST: u32 = 1000;
    let most = asked.limit.unwrap_or(USUAL).min(MOST);
    gateway.with(|core| core.view().read(|db| log::read(db, most, asked.after)))
}

pub async fn suspend_device(gateway: Gateway, caller: Caller, asked: SuspendDevice) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_suspend(step, &caller, asked.device)?;
            step.set(&asked)
        })
    })
}

pub async fn resume_device(gateway: Gateway, caller: Caller, asked: ResumeDevice) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_suspend(step, &caller, asked.device)?;
            step.set(&asked)
        })
    })
}

pub async fn settle_question(
    gateway: Gateway,
    caller: Caller,
    asked: SettleQuestion,
) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_settle(step, &caller, asked.device)?;
            step.set(&asked)
        })
    })
}

pub async fn remove_device(gateway: Gateway, caller: Caller, asked: RemoveDevice) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_remove(step, &caller, asked.device)?;
            step.set(&asked)
        })
    })
}

pub async fn replace_device(gateway: Gateway, caller: Caller, asked: ReplaceDevice) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            replace(step, &caller, &asked)
        })
    })
}

pub async fn leave(gateway: Gateway, caller: Caller, _: Leave) -> Result<()> {
    let device = caller.device();
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_remove(step, &caller, device)?;
            step.set(&RemoveDevice { device })
        })
    })
}
