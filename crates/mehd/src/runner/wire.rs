use meh_link::release::Version;
use meh_proto::{
    event::{EventKind, Live, ModelChoice},
    id::ThreadId,
    profile::{Account, Harness},
    quota::Reading,
    tally::Tally,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

mod version {
    use meh_link::release::Version;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<Version>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(version) => s.serialize_some(&version.to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Version>, D::Error> {
        let text = Option::<String>::deserialize(d)?;
        Ok(text.and_then(|text| text.parse().ok()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub steer: bool,
    pub steers_at_once: bool,
    pub names_threads: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum NotSent {
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Never(String),
    #[error("the agent stopped before it got this")]
    Stopped,
    #[error("the agent stopped, and may have got this")]
    Unsure,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgramSpec {
    pub path: PathBuf,
    #[serde(with = "version")]
    pub version: Option<Version>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarSpec {
    pub node: PathBuf,
    pub script: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cloud {
    pub project: String,
    pub location: String,
}

impl Cloud {
    pub fn of(account: &Account) -> Option<Self> {
        match account {
            Account::AgentPlatform { project, location } => Some(Self {
                project: project.clone(),
                location: location.clone(),
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanSpec {
    pub name: String,
    pub api: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignInSpec {
    pub home: Option<PathBuf>,
    pub api_key: Option<String>,
    pub plan: Option<PlanSpec>,
    pub cloud: Option<Cloud>,
    pub as_it_is: bool,
    pub on_plan: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgramMatch {
    Exact(PathBuf),
    Prefix(PathBuf),
}

impl ProgramMatch {
    pub fn matches(&self, program: &str) -> bool {
        match self {
            Self::Exact(own) => Path::new(program) == own,
            Self::Prefix(prefix) => program.starts_with(&*prefix.to_string_lossy()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartSession {
    pub thread: ThreadId,
    pub harness: Harness,
    pub program: ProgramSpec,
    #[serde(default)]
    pub sidecar: Option<SidecarSpec>,
    #[serde(default)]
    pub sign_in: SignInSpec,
    pub folder: PathBuf,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub resume: Option<String>,
    #[serde(default)]
    pub counted: Tally,
    #[serde(default)]
    pub has_no_plans: bool,
    pub choice: ModelChoice,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub path: Option<String>,
    pub instructions: String,
    #[serde(default)]
    pub tools: Value,
    #[serde(default)]
    pub servers: Vec<String>,
    #[serde(default)]
    pub skills: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartOutcome {
    Started {
        session: String,
        capabilities: Capabilities,
    },
    NotSignedIn,
    SessionGone,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloseWhen {
    Idle,
    MakeWay,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloseOutcome {
    Closed,
    Busy,
    NotFound,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InterruptOutcome {
    Interrupted,
    MustEnd,
    NotRunning,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DurableOutput {
    Event(EventKind),
    HasNoPlans(bool),
    Session(String),
    Title(String),
    SignedOut,
    Heard { handover: String, is_saved: bool },
    Dropped(String),
    Ended { error: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EphemeralOutput {
    Live(Live),
    Quota(Vec<Reading>),
    Capabilities(Capabilities),
    ToolDone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SessionOutput {
    Durable(DurableOutput),
    Ephemeral(EphemeralOutput),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptKind {
    Setup,
    Cleanup,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartScript {
    pub thread: ThreadId,
    pub kind: ScriptKind,
    pub script: String,
    pub folder: PathBuf,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub path: Option<String>,
    pub limit_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::{TurnEnd, Usage};
    use serde_json::json;

    fn round_trip<T>(value: &T)
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        let encoded = serde_json::to_string(value).unwrap();
        let decoded: T = serde_json::from_str(&encoded).unwrap();
        assert_eq!(&decoded, value, "{encoded}");
    }

    #[test]
    fn start_session_and_outcomes_round_trip_with_defaults() {
        let start = StartSession {
            thread: ThreadId::made_at(7),
            harness: Harness::Codex,
            program: ProgramSpec {
                path: PathBuf::from("/opt/agents/codex"),
                version: Some(Version::new(0, 150, 0)),
            },
            sidecar: Some(SidecarSpec {
                node: PathBuf::from("/opt/node"),
                script: PathBuf::from("/opt/claude.mjs"),
            }),
            sign_in: SignInSpec {
                home: Some(PathBuf::from("/accounts/a")),
                api_key: Some("sk-1".to_owned()),
                plan: Some(PlanSpec {
                    name: "chatgpt-1".to_owned(),
                    api: "https://api.openai.com/v1".to_owned(),
                }),
                cloud: Some(Cloud {
                    project: "p".to_owned(),
                    location: "us-central1".to_owned(),
                }),
                as_it_is: true,
                on_plan: true,
            },
            folder: PathBuf::from("/work/tree"),
            title: Some("Fix bug".to_owned()),
            resume: Some("session-1".to_owned()),
            counted: Tally::from(Usage {
                output: 42,
                ..Usage::default()
            }),
            has_no_plans: true,
            choice: ModelChoice {
                model: "gpt".to_owned(),
                effort: Some("high".to_owned()),
            },
            port: Some(4100),
            path: Some("/usr/bin:/bin".to_owned()),
            instructions: "Be helpful.".to_owned(),
            tools: json!([{"name": "notify"}]),
            servers: vec!["github".to_owned()],
            skills: vec![PathBuf::from("/skills/one")],
        };
        round_trip(&start);

        let minimal = json!({
            "thread": start.thread,
            "harness": "claude_code",
            "program": {"path": "/opt/claude"},
            "folder": "/work/tree",
            "choice": {"model": "sonnet"},
            "instructions": "Hi"
        });
        let decoded: StartSession = serde_json::from_value(minimal).unwrap();
        assert_eq!(decoded.program.version, None);
        assert_eq!(decoded.sign_in, SignInSpec::default());
        assert!(decoded.servers.is_empty());
        assert!(decoded.skills.is_empty());

        for outcome in [
            StartOutcome::Started {
                session: "s1".to_owned(),
                capabilities: Capabilities {
                    steer: true,
                    steers_at_once: false,
                    names_threads: true,
                },
            },
            StartOutcome::NotSignedIn,
            StartOutcome::SessionGone,
            StartOutcome::Failed("broken".to_owned()),
        ] {
            round_trip(&outcome);
        }
    }

    #[test]
    fn outputs_control_outcomes_and_scripts_round_trip() {
        for output in [
            SessionOutput::Durable(DurableOutput::Event(EventKind::TurnStarted)),
            SessionOutput::Durable(DurableOutput::Event(EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage: Usage::default().into(),
            })),
            SessionOutput::Durable(DurableOutput::HasNoPlans(true)),
            SessionOutput::Durable(DurableOutput::Session("s2".to_owned())),
            SessionOutput::Durable(DurableOutput::Title("Title".to_owned())),
            SessionOutput::Durable(DurableOutput::SignedOut),
            SessionOutput::Durable(DurableOutput::Heard {
                handover: "h1".to_owned(),
                is_saved: true,
            }),
            SessionOutput::Durable(DurableOutput::Dropped("h2".to_owned())),
            SessionOutput::Durable(DurableOutput::Ended { error: None }),
            SessionOutput::Durable(DurableOutput::Ended {
                error: Some("stopped".to_owned()),
            }),
            SessionOutput::Ephemeral(EphemeralOutput::Live(Live::Thinking)),
            SessionOutput::Ephemeral(EphemeralOutput::Quota(vec![])),
            SessionOutput::Ephemeral(EphemeralOutput::Capabilities(Capabilities {
                steer: true,
                steers_at_once: true,
                names_threads: false,
            })),
            SessionOutput::Ephemeral(EphemeralOutput::ToolDone),
        ] {
            round_trip(&output);
        }

        for err in [
            NotSent::Refused("no".to_owned()),
            NotSent::Never("too big".to_owned()),
            NotSent::Stopped,
            NotSent::Unsure,
        ] {
            round_trip(&err);
        }

        for when in [CloseWhen::Idle, CloseWhen::MakeWay, CloseWhen::Always] {
            round_trip(&when);
        }
        for outcome in [
            CloseOutcome::Closed,
            CloseOutcome::Busy,
            CloseOutcome::NotFound,
        ] {
            round_trip(&outcome);
        }
        for outcome in [
            InterruptOutcome::Interrupted,
            InterruptOutcome::MustEnd,
            InterruptOutcome::NotRunning,
            InterruptOutcome::Failed("err".to_owned()),
        ] {
            round_trip(&outcome);
        }
        for matcher in [
            ProgramMatch::Exact(PathBuf::from("/bin/agent")),
            ProgramMatch::Prefix(PathBuf::from("/opt/agents/codex-")),
        ] {
            round_trip(&matcher);
        }
        assert!(ProgramMatch::Exact(PathBuf::from("/bin/a")).matches("/bin/a"));
        assert!(!ProgramMatch::Exact(PathBuf::from("/bin/a")).matches("/bin/ab"));
        assert!(ProgramMatch::Prefix(PathBuf::from("/opt/codex-")).matches("/opt/codex-1.0/bin"));
        assert!(!ProgramMatch::Prefix(PathBuf::from("/opt/codex-")).matches("/opt/other"));

        let script = StartScript {
            thread: ThreadId::made_at(9),
            kind: ScriptKind::Setup,
            script: "npm ci".to_owned(),
            folder: PathBuf::from("/work/tree"),
            port: Some(4100),
            path: Some("/usr/bin".to_owned()),
            limit_ms: 30_000,
        };
        round_trip(&script);
        let minimal_script: StartScript = serde_json::from_value(json!({
            "thread": script.thread,
            "kind": "Cleanup",
            "script": "true",
            "folder": "/work/tree",
            "limit_ms": 1000
        }))
        .unwrap();
        assert_eq!(minimal_script.kind, ScriptKind::Cleanup);
        assert_eq!(minimal_script.port, None);
        assert_eq!(minimal_script.path, None);

        let partial_caps: Capabilities = serde_json::from_str(r#"{"steer":true}"#).unwrap();
        assert_eq!(
            partial_caps,
            Capabilities {
                steer: true,
                steers_at_once: false,
                names_threads: false,
            }
        );
    }
}
