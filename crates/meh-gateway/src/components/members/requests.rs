use super::{
    join_requests, may_remove, may_settle, may_suspend, may_turn_scope, pairing, replace,
    signing_in::{make_challenge, sign_in},
};
use crate::{
    Gateway, GatewayError, Keep, Result, View,
    base::log,
    now_ms,
    shared::{access::Caller, api::Routes},
};
use meh_link::{
    api::{
        Hidden,
        members::{
            GatewaySeen, GetLog, Knock, Knocked, Leave, Log, MakeCode, NewCode, PairingStarted,
            RemoveDevice, ReplaceDevice, ResumeDevice, SeeGateway, SettleQuestion, StartPairing,
            SuspendDevice, TurnAway, TurnScope, TypeCode,
        },
    },
    pairing::Code,
};

pub fn routes() -> Routes {
    Routes::default()
        .open(start_pairing)
        .open(make_challenge)
        .open_from(sign_in)
        .open(see_gateway)
        .open(request_join)
        .on(turn_away)
        .on(make_code)
        .on(type_code)
        .on(get_log)
        .on(suspend_device)
        .on(resume_device)
        .on(turn_scope)
        .on(settle_question)
        .on(remove_device)
        .on(replace_device)
        .on(leave)
}

pub async fn start_pairing(gateway: Gateway, asked: StartPairing) -> Result<PairingStarted> {
    gateway.with(|core| pairing::start(&mut core.view(), &asked, now_ms()))
}

pub async fn see_gateway(gateway: Gateway, _: SeeGateway) -> Result<GatewaySeen> {
    gateway.with(|core| {
        let view = core.view();
        view.still_works()?;
        let own = view.own();
        let its = view.index().state.devices.get(&own);
        let its = its.ok_or(GatewayError::NotPaired)?;
        Ok(GatewaySeen {
            gateway: own,
            name: its.name.clone(),
        })
    })
}

pub async fn request_join(gateway: Gateway, asked: Knock) -> Result<Knocked> {
    gateway.with(|core| join_requests::handle(&mut core.view(), asked, now_ms()))
}

pub async fn turn_away(gateway: Gateway, caller: Caller, asked: TurnAway) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::Soon, |step| {
            step.beyond_doubt(&caller)?;
            join_requests::reject(step, asked.device);
            Ok(())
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
        pairing::takes(view, caller.device(), code, asked.device, now_ms());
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

pub async fn turn_scope(gateway: Gateway, caller: Caller, asked: TurnScope) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_turn_scope(step, &caller, asked.device)?;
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
