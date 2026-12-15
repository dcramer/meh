//! What Codex needs to run on a ChatGPT plan that the gateway is signed in to.
//! <https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server>

use super::{Plan, SignIn};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Settings for Codex. It asks for a new token by itself, instead of being started again with
/// one. Codex notes the provider's name in each thread, and needs it unchanged to resume.
pub fn settings(plan: &Plan, models: Option<&Path>) -> Vec<String> {
    let api = json!(plan.api);
    let (command, args) = (json!(plan.token.first()), json!(plan.token.get(1..)));
    let auth =
        format!("{{command={command},args={args},timeout_ms=15000,refresh_interval_ms=300000}}");
    let provider = format!(
        "{{name=\"ChatGPT plan\",base_url={api},wire_api=\"responses\",\
         requires_openai_auth=false,supports_websockets=false,auth={auth}}}"
    );
    let models = models.map(|file| format!("model_catalog_json={}", json!(file)));
    [
        "model_provider=\"chatgpt_plan\"".to_owned(),
        format!("model_providers.chatgpt_plan={provider}"),
    ]
    .into_iter()
    .chain(models)
    .flat_map(|setting| ["-c".to_owned(), setting])
    .collect()
}

/// One for each version of Codex, because what's in it can change.
pub fn models_file(home: &Path, version: &str) -> PathBuf {
    home.join(format!("models-{version}.json"))
}

/// Write down which models the plan has, for Codex to go by. Its own list has it use tool
/// search, and OpenAI refuses that on this connection.
pub async fn prepare(
    codex: &Path,
    version: &str,
    sign_in: &SignIn,
    checking: bool,
) -> Result<(), String> {
    let (Some(plan), Some(home)) = (&sign_in.plan, &sign_in.home) else {
        return Ok(());
    };
    let file = models_file(home, version);
    let written = std::fs::metadata(&file).and_then(|about| about.modified());
    let age = written.ok().and_then(|at| at.elapsed().ok());
    if !checking && age.is_some_and(|age| age < DAY) {
        return Ok(());
    }
    let mut listed = match list(plan, version).await {
        Ok(listed) => listed,
        Err(error) if checking => return Err(error),
        // Better than a thread that won't start.
        Err(_) if age.is_some() => return Ok(()),
        Err(_) => json!(null),
    };
    let known = |listed: &Value| {
        listed["models"]
            .as_array()
            .is_some_and(|all| !all.is_empty())
    };
    if !known(&listed) {
        let own = Command::new(codex)
            .args(["debug", "models", "--bundled"])
            .env("CODEX_HOME", home)
            .output();
        let own = own
            .await
            .map_err(|e| format!("couldn't start Codex: {e}"))?;
        listed = serde_json::from_slice(&own.stdout).unwrap_or_default();
        if !known(&listed) {
            return Err("Codex didn't say which models it knows".to_owned());
        }
    }
    for model in listed["models"].as_array_mut().into_iter().flatten() {
        model["supports_search_tool"] = json!(false);
    }
    // Whole, or not at all: another thread may be starting.
    let partial = file.with_extension(format!("{:x}", rand::random::<u32>()));
    std::fs::write(&partial, listed.to_string())
        .and_then(|()| std::fs::rename(&partial, &file))
        .map_err(|e| format!("couldn't save the plan's models: {e}"))
}

/// Codex asks the same way.
async fn list(plan: &Plan, version: &str) -> Result<Value, String> {
    let [program, args @ ..] = &plan.token[..] else {
        return Err("this computer has no ChatGPT sign-in".to_owned());
    };
    let token = Command::new(program).args(args).output().await;
    let token = token.map_err(|e| format!("couldn't get your ChatGPT sign-in: {e}"))?;
    if !token.status.success() {
        return Err("this computer has no ChatGPT sign-in".to_owned());
    }
    let http = meh_link::tls::internet()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let asked = http
        .get(format!("{}/models?client_version={version}", plan.api))
        .bearer_auth(String::from_utf8_lossy(&token.stdout).trim());
    // The error could name the address, but never the token.
    let reply = asked.send().await;
    let reply = reply.map_err(|_| "couldn't reach OpenAI to see your plan's models".to_owned())?;
    let status = reply.status();
    if !status.is_success() {
        return Err(format!(
            "OpenAI wouldn't say which models your plan has: {status}"
        ));
    }
    let text = reply.text().await.unwrap_or_default();
    Ok(serde_json::from_str(&text).unwrap_or_default())
}
