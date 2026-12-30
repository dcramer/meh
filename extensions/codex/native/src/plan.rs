use meh_harness::timed_command::answer_within;
use meh_link::scoped_http::{RedirectPolicy, ScopedHttpClient};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const MAKER: &str = "openai";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
pub const UNKNOWN_VERSION: &str = "0.0.0";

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

enum Saved {
    Ready,
    MissingOrInvalid,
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
    if !checking
        && age.is_some_and(|age| age < DAY)
        && matches!(patch_saved_models(&file, &Whose::ThePlans)?, Saved::Ready)
    {
        return Ok(());
    }
    match list(api, token, version).await {
        Ok(mut listed) if is_valid_catalog(&listed) => {
            normalize(&mut listed, &Whose::ThePlans);
            return save(&file, &listed, None);
        }
        Err(error) if checking => return Err(error),
        Ok(_) | Err(_) if !checking => {
            if matches!(patch_saved_models(&file, &Whose::ThePlans)?, Saved::Ready) {
                return Ok(());
            }
        }
        Ok(_) | Err(_) => {}
    }
    let mut listed = its_own(codex, home, path).await?;
    normalize(&mut listed, &Whose::ThePlans);
    let stale = SystemTime::now().checked_sub(2 * DAY);
    save(&file, &listed, stale)
}

pub async fn prepare_for_a_provider(
    codex: &Path,
    home: &Path,
    version: &str,
    path: Option<&str>,
) -> Result<(), String> {
    let file = models_file(home, version);
    if version != UNKNOWN_VERSION
        && matches!(patch_saved_models(&file, &Whose::AProviders)?, Saved::Ready)
    {
        return Ok(());
    }
    let mut listed = its_own(codex, home, path).await?;
    normalize(&mut listed, &Whose::AProviders);
    save(&file, &listed, None)
}

fn patch_saved_models(file: &Path, whose: &Whose) -> Result<Saved, String> {
    let text = match std::fs::read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Saved::MissingOrInvalid);
        }
        Err(error) => return Err(format!("couldn't read the models for Codex: {error}")),
    };
    let modified = std::fs::metadata(file)
        .and_then(|about| about.modified())
        .ok();
    let Ok(saved) = serde_json::from_slice::<Value>(&text) else {
        return Ok(Saved::MissingOrInvalid);
    };
    if !is_valid_catalog(&saved) {
        return Ok(Saved::MissingOrInvalid);
    }
    let mut listed = saved.clone();
    normalize(&mut listed, whose);
    if listed != saved {
        save(file, &listed, modified)?;
    }
    Ok(Saved::Ready)
}

fn is_valid_catalog(listed: &Value) -> bool {
    let Some(models) = listed.get("models").and_then(Value::as_array) else {
        return false;
    };
    !models.is_empty()
        && models.iter().all(|model| {
            let Some(object) = model.as_object() else {
                return false;
            };
            let has_slug = object
                .get("slug")
                .and_then(Value::as_str)
                .is_some_and(|slug| !slug.is_empty());
            let valid_modalities = object
                .get("input_modalities")
                .is_none_or(|value| value.is_array() || value.is_null());
            has_slug && valid_modalities
        })
}

async fn its_own(codex: &Path, home: &Path, path: Option<&str>) -> Result<Value, String> {
    std::fs::create_dir_all(home).map_err(|e| format!("couldn't prepare Codex's folder: {e}"))?;
    let mut asks = Command::new(codex);
    asks.args(["debug", "models", "--bundled"])
        .envs(path.map(|path| ("PATH", path)))
        .env("CODEX_HOME", home);
    let own = answer_within(ANSWERS_WITHIN, asks).await;
    let own = own.ok_or("Codex took too long to say which models it knows")?;
    let own = own.map_err(|e| format!("couldn't start Codex: {e}"))?;
    let listed = serde_json::from_slice(&own.stdout).unwrap_or_default();
    match is_valid_catalog(&listed) {
        true => Ok(listed),
        false => Err("Codex didn't say which models it knows".to_owned()),
    }
}

fn save(file: &Path, listed: &Value, modified: Option<SystemTime>) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("couldn't save the models for Codex: {e}"))?;
    }
    let partial = file.with_extension(format!("{:x}", rand::random::<u32>()));
    let write = || -> std::io::Result<()> {
        let mut out = std::fs::File::create(&partial)?;
        out.write_all(listed.to_string().as_bytes())?;
        if let Some(at) = modified {
            let _ = out.set_modified(at);
        }
        drop(out);
        std::fs::rename(&partial, file)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        format!("couldn't save the models for Codex: {e}")
    })
}

fn normalize(listed: &mut Value, whose: &Whose) {
    if matches!(whose, Whose::AProviders) {
        ensure_provider_aliases(listed);
    }
    for model in listed
        .get_mut("models")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let Some(object) = model.as_object_mut() else {
            continue;
        };
        match whose {
            Whose::ThePlans => {
                if !looks_tools_up_in_its_own_code(object) {
                    object.insert("supports_search_tool".to_owned(), json!(false));
                }
            }
            Whose::AProviders => {
                object.insert("use_responses_lite".to_owned(), json!(false));
                object.insert("supports_search_tool".to_owned(), json!(false));
                object.insert("tool_mode".to_owned(), json!(null));
            }
        }
        if has_helpers_that_message_each_other(object) {
            object.insert("multi_agent_version".to_owned(), json!("v1"));
        }
        strip_unsupported_input_modalities(object);
    }
}

fn ensure_provider_aliases(listed: &mut Value) {
    let Some(models) = listed.get_mut("models").and_then(Value::as_array_mut) else {
        return;
    };
    let prefix = format!("{MAKER}/");
    let doubled = format!("{prefix}{prefix}");
    let mut existing = HashSet::new();
    models.retain(|model| {
        let Some(slug) = model.get("slug").and_then(Value::as_str) else {
            return false;
        };
        !slug.starts_with(&doubled) && existing.insert(slug.to_owned())
    });
    let mut extras = Vec::new();
    for model in models.iter() {
        let Some(slug) = model.get("slug").and_then(Value::as_str) else {
            continue;
        };
        let counterpart = match slug.strip_prefix(&prefix) {
            Some(bare) if !bare.is_empty() => bare.to_owned(),
            Some(_) => continue,
            None => format!("{prefix}{slug}"),
        };
        if existing.insert(counterpart.clone()) {
            let mut copy = model.clone();
            if let Some(object) = copy.as_object_mut() {
                object.insert("slug".to_owned(), json!(counterpart));
            }
            extras.push(copy);
        }
    }
    models.extend(extras);
}

fn strip_unsupported_input_modalities(model: &mut Map<String, Value>) {
    if model.get("input_modalities").is_some_and(Value::is_null) {
        model.remove("input_modalities");
        return;
    }
    if let Some(modalities) = model
        .get_mut("input_modalities")
        .and_then(Value::as_array_mut)
    {
        modalities.retain(|modality| {
            modality
                .as_str()
                .is_some_and(|kind| ["text", "image", "file"].contains(&kind))
        });
    }
}

fn has_helpers_that_message_each_other(model: &Map<String, Value>) -> bool {
    let version = model.get("multi_agent_version").and_then(Value::as_str);
    version.is_some_and(|version| !["v1", "disabled"].contains(&version))
}

fn looks_tools_up_in_its_own_code(model: &Map<String, Value>) -> bool {
    model.get("tool_mode").and_then(Value::as_str) == Some("code_mode_only")
        && model
            .get("deferred_message_user_tools")
            .and_then(Value::as_bool)
            != Some(true)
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
    use crate::param_allowlist;
    use meh_harness::param_allowlist::unlisted_setting;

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
        normalize(&mut listed, &Whose::ThePlans);
        let models = listed["models"].as_array().unwrap().iter();
        let looks_up: Vec<_> = models
            .filter(|model| model["supports_search_tool"] == true)
            .map(|model| model["slug"].as_str().unwrap())
            .collect();
        assert_eq!(looks_up, ["in-code"]);
    }

    #[test]
    fn no_model_gets_helpers_whose_messages_a_plan_refuses() {
        let mut listed = json!({"models": [
            {"slug": "a", "multi_agent_version": "v3"},
            {"slug": "b", "multi_agent_version": "v2"},
            {"slug": "c", "multi_agent_version": "v1"},
            {"slug": "d", "multi_agent_version": "disabled"},
            {"slug": "e", "multi_agent_version": null},
            {"slug": "f"},
        ]});
        normalize(&mut listed, &Whose::ThePlans);
        let models = listed["models"].as_array().unwrap();
        let kept: Vec<_> = models
            .iter()
            .map(|model| model.get("multi_agent_version"))
            .collect();
        assert_eq!(
            kept,
            [
                Some(&json!("v1")),
                Some(&json!("v1")),
                Some(&json!("v1")),
                Some(&json!("disabled")),
                Some(&json!(null)),
                None,
            ]
        );
    }

    #[test]
    fn no_model_takes_input_modalities_a_plan_refuses() {
        let mut listed = json!({"models": [
            {"slug": "astra", "input_modalities": ["text", "image", "audio"]},
            {"slug": "video", "input_modalities": ["text", "image", "audio", "video"]},
            {"slug": "files", "input_modalities": ["text", "image", "file"]},
            {"slug": "plain", "input_modalities": ["text", "image"]},
            {"slug": "unsaid"},
            {"slug": "damaged", "input_modalities": null},
        ]});
        normalize(&mut listed, &Whose::ThePlans);
        let models = listed["models"].as_array().unwrap();
        let kept: Vec<_> = models
            .iter()
            .map(|model| model.get("input_modalities"))
            .collect();
        assert_eq!(
            kept,
            [
                Some(&json!(["text", "image"])),
                Some(&json!(["text", "image"])),
                Some(&json!(["text", "image", "file"])),
                Some(&json!(["text", "image"])),
                None,
                None,
            ],
            "missing input_modalities stays absent and null input_modalities is removed"
        );
        let once = listed.clone();
        normalize(&mut listed, &Whose::ThePlans);
        assert_eq!(listed, once, "normalization is idempotent");
    }

    #[test]
    fn catalog_validation_rejects_corrupt_or_incomplete_entries() {
        for bad in [
            json!(null),
            json!({}),
            json!({"models": []}),
            json!({"models": [42]}),
            json!({"models": [{}]}),
            json!({"models": [{"slug": ""}]}),
            json!({"models": [{"slug": "ok"}, {"slug": 7}]}),
            json!({"models": [{"slug": "ok", "input_modalities": "text"}]}),
        ] {
            assert!(!is_valid_catalog(&bad), "{bad}");
        }
        assert!(is_valid_catalog(&json!({"models": [{"slug": "ok"}]})));
        assert!(is_valid_catalog(
            &json!({"models": [{"slug": "ok", "input_modalities": null}]})
        ));
    }

    #[test]
    fn provider_normalization_deduplicates_aliases_and_strips_incompatible_fields() {
        let mut listed = json!({"models": [
            {
                "slug": "gpt-6.3-astra",
                "use_responses_lite": true,
                "supports_search_tool": true,
                "tool_mode": "code_mode_only",
                "multi_agent_version": "v2",
                "input_modalities": ["text", "image", "audio"],
            },
            {
                "slug": "gpt-5.5",
                "multi_agent_version": null,
            },
            {
                "slug": "openai/gpt-5.5",
                "multi_agent_version": "v2",
            },
            {
                "slug": "openai/gpt-5.5",
                "multi_agent_version": "v2",
            },
            {
                "slug": "openai/openai/gpt-5.5",
                "multi_agent_version": "v2",
            },
            {
                "slug": "openai/gpt-only-prefixed",
                "input_modalities": ["text", "image", "audio"],
            },
        ]});
        normalize(&mut listed, &Whose::AProviders);
        let models = listed["models"].as_array().unwrap();
        let slugs: Vec<_> = models.iter().map(|m| m["slug"].as_str().unwrap()).collect();
        assert_eq!(
            slugs,
            [
                "gpt-6.3-astra",
                "gpt-5.5",
                "openai/gpt-5.5",
                "openai/gpt-only-prefixed",
                "openai/gpt-6.3-astra",
                "gpt-only-prefixed",
            ]
        );
        for model in models {
            assert_eq!(model["use_responses_lite"], false);
            assert_eq!(model["supports_search_tool"], false);
            assert_eq!(model["tool_mode"], Value::Null);
            assert_ne!(model.get("multi_agent_version"), Some(&json!("v2")));
            if let Some(modalities) = model.get("input_modalities") {
                assert_eq!(modalities, &json!(["text", "image"]));
            }
        }
        assert!(models[1].get("input_modalities").is_none());
        let once = listed.clone();
        normalize(&mut listed, &Whose::AProviders);
        assert_eq!(listed, once, "provider normalization is idempotent");
    }

    #[test]
    fn settings_stay_compatible_with_older_sandbox_runners() {
        let models = Path::new("/tmp/models.json");
        let args = settings(
            &Whose::ThePlans,
            "https://api.openai.com/v1",
            &Token::In("MEH_MODELS_KEY"),
            Some(models),
            &BTreeMap::new(),
        );
        assert_eq!(unlisted_setting(&param_allowlist::SETTINGS, &args), None);
        assert!(
            !args
                .iter()
                .any(|arg| arg.starts_with("features.multi_agent_v2")),
            "older sandbox runners reject features.multi_agent_v2 over the wire"
        );
    }

    #[tokio::test]
    async fn saved_catalog_damaged_with_null_input_modalities_is_repaired() {
        let home = meh_testing::TestDir::new();
        let file = models_file(&home, "0.180.0");
        let damaged = json!({"models": [{"slug": "gpt-6.3-astra", "input_modalities": null}]});
        std::fs::write(&file, damaged.to_string()).unwrap();
        prepare(
            Path::new("isnt-asked"),
            "https://isnt.asked",
            &[],
            &home,
            "0.180.0",
            None,
            false,
        )
        .await
        .unwrap();
        let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert!(kept["models"][0].get("input_modalities").is_none());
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
        let day_old = SystemTime::now() - 2 * DAY;
        for written in [SystemTime::now(), day_old] {
            std::fs::write(&file, saved.to_string()).unwrap();
            let its = std::fs::File::options().write(true).open(&file).unwrap();
            its.set_modified(written).unwrap();
            let expected_mtime = std::fs::metadata(&file).unwrap().modified().unwrap();
            prepared().await.unwrap();
            let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(kept["models"][0]["multi_agent_version"], "v1");
            assert_eq!(
                kept["models"][0]["input_modalities"],
                json!(["text", "image"])
            );
            let after_patch = std::fs::metadata(&file).unwrap().modified().unwrap();
            assert_eq!(
                after_patch, expected_mtime,
                "patching keeps the original modified time"
            );
        }
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        prepared().await.unwrap();
        let after = std::fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(before, after, "nothing changed, so it isn't written again");
    }

    #[tokio::test]
    async fn corrupt_cache_and_bundled_fallback_recover_cleanly() {
        let home = meh_testing::TestDir::new();
        let bundled = json!({"models": [{
            "slug": "gpt-6.3-astra",
            "multi_agent_version": "v2",
            "input_modalities": ["text", "image", "audio"],
            "tool_mode": "code_mode_only",
            "supports_search_tool": true,
        }]});
        let codex = home.join("fake-codex");
        meh_testing::write_stub_script(&home, "fake-codex", &format!("printf '%s' '{bundled}'"));

        let file = models_file(&home, "0.180.0");
        std::fs::write(&file, "not valid json").unwrap();
        prepare(
            &codex,
            "https://isnt.asked",
            &[],
            &home,
            "0.180.0",
            None,
            false,
        )
        .await
        .unwrap();
        let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(kept["models"][0]["multi_agent_version"], "v1");
        assert_eq!(
            kept["models"][0]["input_modalities"],
            json!(["text", "image"])
        );
        let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
        assert!(
            modified <= SystemTime::now() - DAY,
            "bundled fallback is saved stale so the next launch retries OpenAI"
        );
    }

    #[tokio::test]
    async fn provider_cache_is_repatched_and_regenerated_when_corrupt_or_unversioned() {
        let home = meh_testing::TestDir::new();
        let bundled = json!({"models": [{
            "slug": "gpt-6.3-astra",
            "use_responses_lite": true,
            "supports_search_tool": true,
            "tool_mode": "code_mode_only",
            "multi_agent_version": "v2",
            "input_modalities": ["text", "image", "audio"],
        }]});
        let codex = home.join("fake-codex");
        meh_testing::write_stub_script(&home, "fake-codex", &format!("printf '%s' '{bundled}'"));

        let file = models_file(&home, "0.180.0");
        let old_saved = json!({"models": [{
            "slug": "gpt-6.3-astra",
            "multi_agent_version": "v2",
            "input_modalities": ["text", "image", "audio"],
        }]});
        std::fs::write(&file, old_saved.to_string()).unwrap();
        prepare_for_a_provider(Path::new("isnt-asked"), &home, "0.180.0", None)
            .await
            .unwrap();
        let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(kept["models"].as_array().unwrap().len(), 2);
        assert_eq!(kept["models"][0]["multi_agent_version"], "v1");
        assert_eq!(
            kept["models"][0]["input_modalities"],
            json!(["text", "image"])
        );
        assert_eq!(kept["models"][1]["slug"], "openai/gpt-6.3-astra");

        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        prepare_for_a_provider(Path::new("isnt-asked"), &home, "0.180.0", None)
            .await
            .unwrap();
        let after = std::fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(
            before, after,
            "already-patched provider cache isn't rewritten"
        );

        std::fs::write(&file, "{\"models\":[42]}").unwrap();
        prepare_for_a_provider(&codex, &home, "0.180.0", None)
            .await
            .unwrap();
        let regenerated: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert!(is_valid_catalog(&regenerated));

        let unversioned = models_file(&home, UNKNOWN_VERSION);
        std::fs::write(
            &unversioned,
            json!({"models": [{"slug": "stale-old-model"}]}).to_string(),
        )
        .unwrap();
        prepare_for_a_provider(&codex, &home, UNKNOWN_VERSION, None)
            .await
            .unwrap();
        let refreshed: Value =
            serde_json::from_slice(&std::fs::read(&unversioned).unwrap()).unwrap();
        assert_eq!(refreshed["models"][0]["slug"], "gpt-6.3-astra");
    }
}
