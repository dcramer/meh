use crate::{ProgramSpec, SignInSpec, StartSession};
use meh_proto::{event::ModelChoice, id::ThreadId, profile::Harness, usage_totals::UsageTotals};
use serde_json::Value;
use std::path::PathBuf;

impl StartSession {
    pub fn pretend(thread: ThreadId, harness: Harness, folder: PathBuf) -> Self {
        Self {
            thread,
            profile: None,
            told: Default::default(),
            models_file: None,
            paid_with: None,
            harness,
            program: ProgramSpec::default(),
            sidecar: None,
            adapter: None,
            sign_in: SignInSpec::default(),
            folder,
            title: None,
            resume: None,
            counted: UsageTotals::default(),
            has_no_plans: false,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            port: None,
            path: None,
            commands: None,
            instructions: String::new(),
            tools: Value::Null,
            servers: vec![],
            skills: vec![],
        }
    }
}
