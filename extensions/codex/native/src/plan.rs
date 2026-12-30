use meh_harness::timed_command::answer_within;
use meh_link::scoped_http::{RedirectPolicy, ScopedHttpClient};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const MAKER: &str = "openai";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

pub fn token_command(program: &Path, socket: &Path, name: &str) -> Vec<String> {
    vec![
        program.display().to_string(),
        "token".to_owned(),
        socket.display().to_string(),
        name.to_owned(),
    ]
}

pub enum Whose {
    ThePlans,
    AProviders,
}

impl Whose {
    fn id(&self) -> &'static str {
        match self {
            Self::ThePlans => "chatgpt_plan",
            Self::AProviders => "shared_key",
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::ThePlans => "ChatGPT plan",
            Self::AProviders => "Shared key",
        }
    }
}

pub enum Token<'a> {
    From(&'a [String]),
    In(&'a str),
}

pub fn settings(
    whose: &Whose,
    api: &str,
    token: &Token<'_>,
    models: Option<&Path>,
    headers: &BTreeMap<String, String>,
) -> Vec<String> {
    let (id, name, api) = (whose.id(), json!(whose.name()), json!(api));
    let signs_in = match token {
        Token::From(command) => {
            let (command, args) = (json!(command.first()), json!(command.get(1..)));
            format!(
                "auth={{command={command},args={args},timeout_ms=15000,refresh_interval_ms=300000}}"
            )
        }
        Token::In(variable) => format!("env_key={}", json!(variable)),
    };
    let headers = headers.iter();
    let headers = headers.map(|(name, is)| format!("{}={}", json!(name), json!(is)));
    let headers: Vec<_> = headers.collect();
    let headers = match headers.is_empty() {
        true => String::new(),
        false => format!(",http_headers={{{}}}", headers.join(",")),
    };
    let provider = format!(
        "{{name={name},base_url={api},wire_api=\"responses\",\
         requires_openai_auth=false,supports_websockets=false,{signs_in}{headers}}}"
    );
    let models = models.map(|file| format!("model_catalog_json={}", json!(file)));
    [
        format!("model_provider={}", json!(id)),
        format!("model_providers.{id}={provider}"),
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
        return patch_saved_models(&file);
    }
    let mut listed = match list(api, token, version).await {
        Ok(listed) => listed,
        Err(error) if checking => return Err(error),
        Err(_) if age.is_some() => return patch_saved_models(&file),
        Err(_) => json!(null),
    };
    if !lists_some(&listed) {
        listed = its_own(codex, home, path).await?;
    }
    keep_to_what_a_plan_takes(&mut listed);
    save(&file, &listed)
}

pub fn patch_saved_models(file: &Path) -> Result<(), String> {
    let Ok(text) = std::fs::read(file) else {
        return Ok(());
    };
    let saved: Value = serde_json::from_slice(&text).unwrap_or_default();
    let mut listed = saved.clone();
    keep_to_what_a_plan_takes(&mut listed);
    match listed == saved {
        true => Ok(()),
        false => save(file, &listed),
    }
}

pub async fn prepare_for_a_provider(
    codex: &Path,
    home: &Path,
    version: &str,
    path: Option<&str>,
) -> Result<(), String> {
    let file = models_file(home, version);
    if file.exists() {
        return Ok(());
    }
    let own = its_own(codex, home, path).await?;
    save(&file, &as_providers_name_them(&own))
}

fn lists_some(listed: &Value) -> bool {
    let all = listed["models"].as_array();
    all.is_some_and(|all| !all.is_empty())
}

async fn its_own(codex: &Path, home: &Path, path: Option<&str>) -> Result<Value, String> {
    let mut asks = Command::new(codex);
    asks.args(["debug", "models", "--bundled"])
        .envs(path.map(|path| ("PATH", path)))
        .env("CODEX_HOME", home);
    let own = answer_within(ANSWERS_WITHIN, asks).await;
    let own = own.ok_or("Codex took too long to say which models it knows")?;
    let own = own.map_err(|e| format!("couldn't start Codex: {e}"))?;
    let listed = serde_json::from_slice(&own.stdout).unwrap_or_default();
    match lists_some(&listed) {
        true => Ok(listed),
        false => Err("Codex didn't say which models it knows".to_owned()),
    }
}

fn save(file: &Path, listed: &Value) -> Result<(), String> {
    let partial = file.with_extension(format!("{:x}", rand::random::<u32>()));
    std::fs::write(&partial, listed.to_string())
        .and_then(|()| std::fs::rename(&partial, file))
        .map_err(|e| format!("couldn't save the models for Codex: {e}"))
}

fn as_providers_name_them(listed: &Value) -> Value {
    let own = listed["models"].as_array().into_iter().flatten();
    let named = own.flat_map(|model| {
        let slug = model["slug"].as_str().unwrap_or_default();
        [slug.to_owned(), format!("{MAKER}/{slug}")].map(|slug| {
            let mut model = model.clone();
            model["slug"] = json!(slug);
            model["use_responses_lite"] = json!(false);
            model["supports_search_tool"] = json!(false);
            model["tool_mode"] = json!(null);
            model
        })
    });
    json!({"models": named.collect::<Vec<_>>()})
}

fn keep_to_what_a_plan_takes(listed: &mut Value) {
    for model in listed["models"].as_array_mut().into_iter().flatten() {
        if !looks_tools_up_in_its_own_code(model) {
            model["supports_search_tool"] = json!(false);
        }
        if has_helpers_that_message_each_other(model) {
            model["multi_agent_version"] = json!("v1");
        }
        strip_unsupported_input_modalities(model);
    }
}

fn strip_unsupported_input_modalities(model: &mut Value) {
    if let Some(modalities) = model["input_modalities"].as_array_mut() {
        modalities.retain(|modality| {
            modality
                .as_str()
                .is_some_and(|kind| ["text", "image", "file"].contains(&kind))
        });
    }
}

fn has_helpers_that_message_each_other(model: &Value) -> bool {
    let version = model["multi_agent_version"].as_str();
    version.is_some_and(|version| !["v1", "disabled"].contains(&version))
}

fn looks_tools_up_in_its_own_code(model: &Value) -> bool {
    model["tool_mode"] == "code_mode_only" && model["deferred_message_user_tools"] != true
}

async fn list(api: &str, token: &[String], version: &str) -> Result<Value, String> {
    let [program, args @ ..] = token else {
        return Err("this device has no ChatGPT sign-in".to_owned());
    };
    let mut asks = Command::new(program);
    asks.args(args);
    let token = answer_within(ANSWERS_WITHIN, asks).await;
    let token = token.ok_or("your ChatGPT sign-in didn't come in time")?;
    let token = token.map_err(|e| format!("couldn't get your ChatGPT sign-in: {e}"))?;
    if !token.status.success() {
        return Err("this device has no ChatGPT sign-in".to_owned());
    }
    let http = meh_link::tls::internet().timeout(Duration::from_secs(20));
    let http = ScopedHttpClient::made(http, RedirectPolicy::Never).map_err(|e| e.to_string())?;
    let at = format!("{api}/models?client_version={version}");
    let at = reqwest::Url::parse(&at).map_err(|e| e.to_string())?;
    let keyed = http.with_bearer(&at, String::from_utf8_lossy(&token.stdout).trim());
    let keyed = keyed.map_err(|e| e.to_string())?;
    let reply = keyed.sends(http.client().get(at)).await;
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

    #[test]
    fn no_model_gets_helpers_whose_messages_a_plan_refuses() {
        let versions = json!(["v3", "v2", "v1", "disabled", null]);
        let versions = versions.as_array().unwrap().iter();
        let models = versions.map(|version| json!({"multi_agent_version": version}));
        let mut listed = json!({"models": models.collect::<Vec<_>>()});
        keep_to_what_a_plan_takes(&mut listed);
        let models = listed["models"].as_array().unwrap().iter();
        let kept: Vec<_> = models.map(|model| &model["multi_agent_version"]).collect();
        assert_eq!(json!(kept), json!(["v1", "v1", "v1", "disabled", null]));
    }

    #[test]
    fn no_model_takes_input_modalities_a_plan_refuses() {
        let mut listed = json!({"models": [
            {"slug": "astra", "input_modalities": ["text", "image", "audio"]},
            {"slug": "video", "input_modalities": ["text", "image", "audio", "video"]},
            {"slug": "files", "input_modalities": ["text", "image", "file"]},
            {"slug": "plain", "input_modalities": ["text", "image"]},
            {"slug": "unsaid"},
        ]});
        keep_to_what_a_plan_takes(&mut listed);
        let kept: Vec<_> = listed["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| &model["input_modalities"])
            .collect();
        assert_eq!(
            json!(kept),
            json!([
                ["text", "image"],
                ["text", "image"],
                ["text", "image", "file"],
                ["text", "image"],
                null,
            ])
        );
    }

    #[tokio::test]
    async fn a_list_an_older_meh_saved_is_kept_to_what_a_plan_takes() {
        let home = meh_testing::TestDir::new();
        let file = models_file(&home, "0.180.0");
        let saved = json!({"models": [{
            "slug": "a",
            "multi_agent_version": "v2",
            "input_modalities": ["text", "image", "audio"],
        }]});
        let prepared = async || {
            let codex = Path::new("isnt-asked");
            let api = "https://isnt.asked";
            prepare(codex, api, &[], &home, "0.180.0", None, false).await
        };
        let day_old = std::time::SystemTime::now() - 2 * DAY;
        for written in [std::time::SystemTime::now(), day_old] {
            std::fs::write(&file, saved.to_string()).unwrap();
            let its = std::fs::File::options().write(true).open(&file).unwrap();
            its.set_modified(written).unwrap();
            prepared().await.unwrap();
            let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(kept["models"][0]["multi_agent_version"], "v1");
            assert_eq!(
                kept["models"][0]["input_modalities"],
                json!(["text", "image"])
            );
        }
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        prepared().await.unwrap();
        let after = std::fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(before, after, "nothing changed, so it isn't written again");
    }
}
