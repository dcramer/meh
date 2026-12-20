use super::{
    Hidden,
    endpoint::{BeforeV2, endpoint},
};
use crate::{
    concern::Concern,
    pairing::{Bytes, DeviceKind, Introduction, Welcome},
    shared::{
        Device, State,
        setting::{CantSet, Setting, there},
    },
};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartPairing {
    pub message: Bytes,
    #[serde(default)]
    pub own_code: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingStarted {
    #[serde(alias = "attempt")]
    pub pairing: String,
    pub message: Bytes,
}

endpoint!(StartPairing: POST "/v2/pairings" (), Anyone => PairingStarted {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::sent_to("/v1/pair/start", json!(self)))
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishPairing {
    #[serde(alias = "attempt")]
    pub pairing: String,
    pub introduction: Introduction,
    pub confirmation: Bytes,
    #[serde(default)]
    pub machine: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingFinished {
    pub welcome: Welcome,
    pub confirmation: Bytes,
}

endpoint!(FinishPairing: POST "/v2/pairings/{pairing}/finish" (pairing), Anyone => PairingFinished {
    fn before_v2(&self) -> Option<BeforeV2> {
        let Self { pairing, introduction, confirmation, machine } = self;
        let body = json!({
            "attempt": pairing,
            "introduction": introduction,
            "confirmation": confirmation,
            "machine": machine,
        });
        Some(BeforeV2::sent_to("/v1/pair/finish", body))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MakeChallenge {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Challenge {
    pub challenge: Bytes,
}

endpoint!(MakeChallenge: POST "/v2/challenges" (), Anyone => Challenge {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::sent_to("/v1/challenge", json!(null)))
    }
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignIn {
    pub device: DeviceId,
    pub challenge: Bytes,
    pub signature: Bytes,
    #[serde(default)]
    pub receipt: Option<Hidden>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Token {
    pub token: Hidden,
    pub expires_in_ms: u64,
    #[serde(default)]
    pub receipt: Option<Hidden>,
}

endpoint!(SignIn: POST "/v2/tokens" (), Anyone => Token {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::sent_to("/v1/token", json!(self)))
    }
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MakeCode {
    #[serde(default)]
    pub kind: Option<DeviceKind>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewCode {
    pub code: Hidden,
    pub expires_ms: u64,
    pub addresses: Vec<String>,
}

endpoint!(MakeCode: POST "/v2/codes" (), Admin => NewCode {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::sent_to("/v1/codes", json!(self)))
    }
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeCode {
    pub code: Hidden,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceId>,
}

endpoint!(TypeCode: POST "/v2/codes/typed" (), Admin => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::sent_to("/v1/codes", json!(self)))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeeGateway {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewaySeen {
    pub gateway: DeviceId,
    pub name: String,
}

endpoint!(SeeGateway: GET "/v2/gateway" (), Anyone => GatewaySeen);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Knock {
    pub device: DeviceId,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Knocked {
    Heard,
    TurnedAway,
    #[serde(other)]
    Unknown,
}

endpoint!(Knock: POST "/v2/knocks" (), Anyone => Knocked);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub device: DeviceId,
    pub name: String,
    pub since_ms: u64,
    #[serde(default)]
    pub typed_wrong: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnAway {
    pub device: DeviceId,
}

endpoint!(TurnAway: POST "/v2/knocks/{device}/turn-away" (device), Admin => ());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetLog {
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub after: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Did {
    pub at_ms: u64,
    pub device: String,
    pub what: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "EitherLog")]
pub struct Log {
    pub items: Vec<Did>,
    pub next: Option<u64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EitherLog {
    Page {
        items: Vec<Did>,
        #[serde(default)]
        next: Option<u64>,
    },
    BeforeV2(Vec<Did>),
}

impl From<EitherLog> for Log {
    fn from(either: EitherLog) -> Self {
        match either {
            EitherLog::Page { items, next } => Self { items, next },
            EitherLog::BeforeV2(items) => Self { items, next: None },
        }
    }
}

endpoint!(GetLog: GET "/v2/log" (), Admin => Log {
    fn before_v2(&self) -> Option<BeforeV2> {
        let limit = self.limit.map(|limit| format!("?limit={limit}"));
        let limit = limit.unwrap_or_default();
        Some(BeforeV2::read_at(&format!("/v1/audit{limit}")))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Update,
    Remove,
    Suspend,
    Settle,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub device: DeviceId,
    pub about: Concern,
    pub since_ms: u64,
    #[serde(default)]
    pub answers: Vec<Answer>,
}

fn is_another(since_ms: u64, seen_ms: Option<u64>) -> bool {
    seen_ms.is_some_and(|seen_ms| seen_ms != since_ms)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuspendDevice {
    pub device: DeviceId,
}

endpoint!(SuspendDevice: POST "/v2/devices/{device}/suspend" (device), Admin => ());

impl Setting for SuspendDevice {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        let device = there(&mut state.devices, &self.device, "device")?;
        if device.suspended.is_none() {
            device.suspended = Some(device.suspended_at(now_ms));
        }
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!("suspended {}", state.device_name(self.device))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeDevice {
    pub device: DeviceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
}

impl ResumeDevice {
    pub fn seen_in(self, state: &State) -> Self {
        let device = state.devices.get(&self.device);
        let suspended = device.and_then(|device| device.suspended);
        let since_ms = suspended.map(|suspended| suspended.since_ms);
        Self { since_ms, ..self }
    }
}

endpoint!(ResumeDevice: POST "/v2/devices/{device}/resume" (device), Admin => ());

impl Setting for ResumeDevice {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        let device = there(&mut state.devices, &self.device, "device")?;
        if let Some(suspended) = &device.suspended
            && is_another(suspended.since_ms, self.since_ms)
        {
            return Err(CantSet::because("it was suspended again since"));
        }
        device.suspended = None;
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!("resumed {}", state.device_name(self.device))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettleQuestion {
    pub device: DeviceId,
    pub question: Concern,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
}

impl SettleQuestion {
    pub fn seen_in(self, state: &State) -> Self {
        let device = state.devices.get(&self.device);
        let since_ms = device.and_then(|device| device.concerns.get(&self.question));
        Self {
            since_ms: since_ms.copied(),
            ..self
        }
    }
}

endpoint!(SettleQuestion:
    POST "/v2/devices/{device}/questions/{question}/settle" (device, question), Admin => ());

impl Setting for SettleQuestion {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if self.question == Concern::Outdated {
            let why = "that's over once the device is updated";
            return Err(CantSet::because(why));
        }
        let device = there(&mut state.devices, &self.device, "device")?;
        if let Some(since_ms) = device.concerns.get(&self.question)
            && is_another(*since_ms, self.since_ms)
        {
            return Err(CantSet::because("there's a new question about it since"));
        }
        device.concerns.remove(&self.question);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let device = state.device_name(self.device);
        match self.question {
            Concern::Joined => format!("said {device} is theirs"),
            Concern::CopiedKey => format!("said the key of {device} is fine"),
            Concern::Outdated => format!("updated {device}"),
            Concern::Unknown => format!("settled a question about {device}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveDevice {
    pub device: DeviceId,
}

endpoint!(RemoveDevice: DELETE "/v2/devices/{device}" (device), Admin => ());

impl Setting for RemoveDevice {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        state.remove_device(self.device);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!("removed {}", state.device_name(self.device))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceDevice {
    pub device: DeviceId,
    pub old: DeviceId,
}

endpoint!(ReplaceDevice: POST "/v2/devices/{device}/replace" (device), Admin => ());

impl Setting for ReplaceDevice {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        let device = there(&mut state.devices, &self.device, "device")?.clone();
        let Some(old) = state.devices.get(&self.old).cloned() else {
            return Ok(());
        };
        if self.device == self.old {
            return Err(CantSet::because("a device can't take its own place"));
        }
        if [device.kind, old.kind] != [DeviceKind::Computer; 2] {
            let why = "only a device that runs threads can take the place of another";
            return Err(CantSet::because(why));
        }
        let mut concerns = device.concerns;
        concerns.remove(&Concern::Joined);
        let device = Device {
            kind: device.kind,
            key: device.key,
            gateway: device.gateway,
            suspended: device.suspended,
            concerns,
            name: old.name,
            group: old.group,
            tags: old.tags,
            no_threads: old.no_threads,
            most_turns: old.most_turns,
        };
        state.remove_device(self.old);
        state.devices.insert(self.device, device);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let (device, old) = (state.device_name(self.device), state.device_name(self.old));
        format!("put {device} in the place of {old}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leave {}

endpoint!(Leave: POST "/v2/leave" (), Member => ());
