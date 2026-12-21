use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

pub fn token_command(program: &Path, socket: &Path, name: &str) -> Vec<String> {
    vec![
        program.display().to_string(),
        "token".to_owned(),
        socket.display().to_string(),
        name.to_owned(),
    ]
}

pub enum Token<'a> {
    From(&'a [String]),
    In(&'a str),
}

pub fn settings(api: &str, token: &Token<'_>, models: Option<&Path>) -> Vec<String> {
    let api = json!(api);
    let signs_in = match token {
        Token::From(command) => {
            let (command, args) = (json!(command.first()), json!(command.get(1..)));
            format!(
                "auth={{command={command},args={args},timeout_ms=15000,refresh_interval_ms=300000}}"
            )
        }
        Token::In(variable) => format!("env_key={}", json!(variable)),
    };
    let provider = format!(
        "{{name=\"ChatGPT plan\",base_url={api},wire_api=\"responses\",\
         requires_openai_auth=false,supports_websockets=false,{signs_in}}}"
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

pub fn models_file(home: &Path, version: &str) -> PathBuf {
    home.join(format!("models-{version}.json"))
}

pub async fn prepare(
    codex: &Path,
    api: &str,
    token: &[String],
    home: &Path,
    version: &str,
    path: Option<&str>,
    checking: bool,
) -> Result<(), String> {
    let file = models_file(home, version);
    let written = std::fs::metadata(&file).and_then(|about| about.modified());
    let age = written.ok().and_then(|at| at.elapsed().ok());
    if !checking && age.is_some_and(|age| age < DAY) {
        return Ok(());
    }
    let mut listed = match list(api, token, version).await {
        Ok(listed) => listed,
        Err(error) if checking => return Err(error),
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
            .envs(path.map(|path| ("PATH", path)))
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
    keep_to_what_a_plan_takes(&mut listed);
    let partial = file.with_extension(format!("{:x}", rand::random::<u32>()));
    std::fs::write(&partial, listed.to_string())
        .and_then(|()| std::fs::rename(&partial, &file))
        .map_err(|e| format!("couldn't save the plan's models: {e}"))
}

fn keep_to_what_a_plan_takes(listed: &mut Value) {
    for model in listed["models"].as_array_mut().into_iter().flatten() {
        if !looks_tools_up_in_its_own_code(model) {
            model["supports_search_tool"] = json!(false);
        }
    }
}

fn looks_tools_up_in_its_own_code(model: &Value) -> bool {
    model["tool_mode"] == "code_mode_only" && model["deferred_message_user_tools"] != true
}

async fn list(api: &str, token: &[String], version: &str) -> Result<Value, String> {
    let [program, args @ ..] = token else {
        return Err("this device has no ChatGPT sign-in".to_owned());
    };
    let token = Command::new(program).args(args).output().await;
    let token = token.map_err(|e| format!("couldn't get your ChatGPT sign-in: {e}"))?;
    if !token.status.success() {
        return Err("this device has no ChatGPT sign-in".to_owned());
    }
    let http = meh_link::tls::internet()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let asked = http
        .get(format!("{api}/models?client_version={version}"))
        .bearer_auth(String::from_utf8_lossy(&token.stdout).trim());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_model_that_would_ask_openai_to_search_gets_every_tool() {
        let mut listed = json!({"models": [
            {"slug": "in-code", "tool_mode": "code_mode_only", "supports_search_tool": true},
            {"slug": "asks", "tool_mode": null, "supports_search_tool": true},
            {"slug": "both", "tool_mode": "code_mode", "supports_search_tool": true},
            {"slug": "unsaid", "supports_search_tool": true},
            {"slug": "never", "tool_mode": "code_mode_only", "supports_search_tool": false},
            {
                "slug": "asks-to-message",
                "tool_mode": "code_mode_only",
                "deferred_message_user_tools": true,
                "supports_search_tool": true
            },
        ]});
        keep_to_what_a_plan_takes(&mut listed);
        let models = listed["models"].as_array().unwrap().iter();
        let looks_up: Vec<_> = models
            .filter(|model| model["supports_search_tool"] == true)
            .map(|model| model["slug"].as_str().unwrap())
            .collect();
        assert_eq!(looks_up, ["in-code"]);
    }
}
