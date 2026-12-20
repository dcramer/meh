use super::State;
use crate::{
    gateway::{
        Gateway, Result, Step,
        shared::{access::Caller, api::asks, signing_in::NOT_OPEN},
    },
    now_ms,
};
use meh_link::{
    answer::Failure,
    api::{
        TerminalAction, TerminalChunk,
        for_worker::Terminal,
        profiles::{AgentSignInState, CancelAgentSignIn, GetAgentSignIn, SendAgentSignInCode},
    },
    pairing::Bytes,
    sign_in::{PlainText, find_complaint, read},
};
use meh_proto::{id::DeviceId, profile::Harness};
use std::{collections::BTreeMap, time::Duration};

const STAYS_OPEN: Duration = Duration::from_secs(15 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Handoffs {
    open: BTreeMap<String, Handoff>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Handoff {
    by: DeviceId,
    device: DeviceId,
    harness: Harness,
    at: u64,
    plain: PlainText,
    state: AgentSignInState,
    until_ms: u64,
}

impl Handoff {
    fn feed(&mut self, chunk: TerminalChunk) {
        let end = chunk.at + chunk.bytes.0.len() as u64;
        let skip = self.at.saturating_sub(chunk.at).min(end - chunk.at) as usize;
        self.plain.push(&chunk.bytes.0[skip..]);
        self.at = self.at.max(end);
        if self.state == AgentSignInState::Starting
            && let Some((url, code)) = read(self.harness.site(), self.plain.shown())
        {
            self.state = AgentSignInState::Open { url, code };
        }
    }

    fn finish(&mut self) {
        if !matches!(self.state, AgentSignInState::Done { .. }) {
            let complaint = find_complaint(self.harness.site(), self.plain.shown());
            self.state = AgentSignInState::Done { complaint };
        }
    }
}

impl Handoffs {
    fn owns(&self, terminal: &str, by: DeviceId, device: DeviceId, now: u64) -> Option<&Handoff> {
        let its = self.open.get(terminal)?;
        (its.by == by && its.device == device && its.until_ms > now).then_some(its)
    }

    fn owns_mut(
        &mut self,
        terminal: &str,
        by: DeviceId,
        device: DeviceId,
        now: u64,
    ) -> Option<&mut Handoff> {
        let its = self.open.get_mut(terminal)?;
        (its.by == by && its.device == device && its.until_ms > now).then_some(its)
    }

    fn prune(&mut self, now: u64) {
        self.open.retain(|_, its| its.until_ms > now);
    }

    fn went(&mut self, device: DeviceId) {
        self.open
            .retain(|_, its| its.by != device && its.device != device);
    }
}

pub(super) fn forget(step: &mut Step, devices: &[DeviceId]) {
    let devices = devices.to_vec();
    step.change(move |state: &mut State| {
        devices.iter().for_each(|its| state.handoffs.went(*its));
    });
}

pub(super) fn watch(
    gateway: &Gateway,
    caller: &Caller,
    device: DeviceId,
    harness: Harness,
    terminal: &str,
) {
    let now = now_ms();
    let until_ms = now + STAYS_OPEN.as_millis() as u64;
    let handoff = Handoff {
        by: caller.device(),
        device,
        harness,
        at: 0,
        plain: PlainText::default(),
        state: AgentSignInState::Starting,
        until_ms,
    };
    gateway.with(|core| {
        let mut view = core.view();
        let handoffs = &mut view.mine_mut::<State>().handoffs;
        handoffs.prune(now);
        handoffs.open.insert(terminal.to_owned(), handoff);
    });
}

pub(super) async fn get(
    gateway: Gateway,
    caller: Caller,
    asked: GetAgentSignIn,
) -> Result<AgentSignInState> {
    let now = now_ms();
    let already_done = gateway.with(|core| {
        let view = core.view();
        let handoffs = &view.mine::<State>().handoffs;
        let its = handoffs
            .owns(&asked.terminal, caller.device(), asked.device, now)
            .ok_or_else(|| Failure::from(NOT_OPEN))?;
        Result::Ok(match &its.state {
            done @ AgentSignInState::Done { .. } => Some(done.clone()),
            _ => None,
        })
    })?;
    if let Some(done) = already_done {
        return Ok(done);
    }
    let read_it = Terminal {
        terminal: asked.terminal.clone(),
        action: TerminalAction::Read,
    };
    let chunk = asks(&gateway, &caller, asked.device, read_it, ANSWERS_WITHIN).await;
    gateway.with(|core| {
        let mut view = core.view();
        let handoffs = &mut view.mine_mut::<State>().handoffs;
        let its = handoffs
            .owns_mut(&asked.terminal, caller.device(), asked.device, now)
            .ok_or_else(|| Failure::from(NOT_OPEN))?;
        match chunk {
            Ok(Some(chunk)) => its.feed(chunk),
            Ok(None) | Err(_) => its.finish(),
        }
        Ok(its.state.clone())
    })
}

pub(super) async fn send_code(
    gateway: Gateway,
    caller: Caller,
    asked: SendAgentSignInCode,
) -> Result<()> {
    let line: String = asked
        .code
        .0
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if line.is_empty() {
        return Err(Failure::from("paste the code from the sign-in page").into());
    }
    let now = now_ms();
    gateway.with(|core| {
        let view = core.view();
        let handoffs = &view.mine::<State>().handoffs;
        let its = handoffs
            .owns(&asked.terminal, caller.device(), asked.device, now)
            .ok_or_else(|| Failure::from(NOT_OPEN))?;
        match &its.state {
            AgentSignInState::Open { code: None, .. } => Result::Ok(()),
            _ => Err(Failure::from(NOT_OPEN).into()),
        }
    })?;
    let bytes = Bytes(format!("{line}\r").into_bytes());
    let send = Terminal {
        terminal: asked.terminal.clone(),
        action: TerminalAction::Type { bytes },
    };
    asks(&gateway, &caller, asked.device, send, ANSWERS_WITHIN).await?;
    gateway.with(|core| {
        let mut view = core.view();
        let handoffs = &mut view.mine_mut::<State>().handoffs;
        if let Some(its) = handoffs.owns_mut(&asked.terminal, caller.device(), asked.device, now)
            && matches!(its.state, AgentSignInState::Open { .. })
        {
            its.state = AgentSignInState::Checking;
        }
    });
    Ok(())
}

pub(super) async fn cancel(
    gateway: Gateway,
    caller: Caller,
    asked: CancelAgentSignIn,
) -> Result<()> {
    let now = now_ms();
    let owned = gateway.with(|core| {
        let mut view = core.view();
        let handoffs = &mut view.mine_mut::<State>().handoffs;
        let owns = handoffs
            .owns(&asked.terminal, caller.device(), asked.device, now)
            .is_some();
        if owns {
            handoffs.open.remove(&asked.terminal);
        }
        owns
    });
    if owned {
        let close = Terminal {
            terminal: asked.terminal,
            action: TerminalAction::Close,
        };
        let _ = asks(&gateway, &caller, asked.device, close, ANSWERS_WITHIN).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_reads_url_and_finishes_with_complaint() {
        let mut handoff = Handoff {
            by: DeviceId::made_at(1),
            device: DeviceId::made_at(2),
            harness: Harness::ALL[2],
            at: 0,
            plain: PlainText::default(),
            state: AgentSignInState::Starting,
            until_ms: 999,
        };
        let chunk = |at, text: &str| TerminalChunk {
            at,
            bytes: Bytes(text.as_bytes().to_vec()),
        };
        let first = "Open https://accounts.google.com/o/oauth2/auth?a=1\r\n";
        handoff.feed(chunk(0, first));
        assert_eq!(handoff.state, AgentSignInState::Starting);
        let second = "Then paste the authorization code:";
        handoff.feed(chunk(first.len() as u64, second));
        assert_eq!(
            handoff.state,
            AgentSignInState::Open {
                url: "https://accounts.google.com/o/oauth2/auth?a=1".into(),
                code: None,
            }
        );
        handoff.feed(chunk(0, first));
        handoff.feed(chunk(
            (first.len() + second.len()) as u64,
            "\r\nerror: invalid_grant\r\n",
        ));
        handoff.finish();
        assert_eq!(
            handoff.state,
            AgentSignInState::Done {
                complaint: Some("error: invalid_grant".into()),
            }
        );
    }
}
