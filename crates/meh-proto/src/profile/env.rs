use std::collections::BTreeMap;

pub const MAX_PROFILE_ENV_ENTRIES: usize = 32;
pub const MAX_PROFILE_ENV_NAME_LEN: usize = 128;
pub const MAX_PROFILE_ENV_VALUE_LEN: usize = 4096;

const BLOCKED_NAMES: &[&str] = &[
    "ALL_PROXY",
    "APPDATA",
    "BASHOPTS",
    "BASH_ENV",
    "BROWSER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_HOME",
    "CDPATH",
    "COMSPEC",
    "DISABLE_AUTOUPDATER",
    "EDITOR",
    "ENV",
    "GCONV_PATH",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_PROJECT",
    "HOME",
    "HOSTALIASES",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "IFS",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "LANG",
    "LANGUAGE",
    "LESSCLOSE",
    "LESSOPEN",
    "LOCALAPPDATA",
    "LOCALDOMAIN",
    "LOGNAME",
    "NODE_EXTRA_CA_CERTS",
    "NODE_PATH",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "NO_PROXY",
    "OLDPWD",
    "OPENAI_PROJECT",
    "PAGER",
    "PATH",
    "PATHEXT",
    "PERL5LIB",
    "PERL5OPT",
    "PROMPT_COMMAND",
    "PS4",
    "PWD",
    "RUBYOPT",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTC_WRAPPER",
    "RUSTUP_HOME",
    "SHELL",
    "SHELLOPTS",
    "SYSTEMROOT",
    "TEMP",
    "TERM",
    "TMP",
    "TMPDIR",
    "TZ",
    "USER",
    "USERPROFILE",
    "VISUAL",
    "_JAVA_OPTIONS",
    "ZDOTDIR",
];

const BLOCKED_PREFIXES: &[&str] = &[
    "AWS_",
    "AZURE_",
    "CURL_",
    "DYLD_",
    "GH_",
    "GITHUB_",
    "GIT_",
    "LC_",
    "LD_",
    "MEH_",
    "NODE_OPTIONS",
    "NPM_",
    "OPENSSL_",
    "OTEL_",
    "PYTHON",
    "SSH_",
    "SSL_",
    "SUDO_",
    "XDG_",
];

const BLOCKED_SUFFIXES: &[&str] = &[
    "_AGENT_DIR",
    "_API_KEY",
    "_AUTH",
    "_AUTOUPDATER",
    "_AUTO_UPDATE",
    "_BASE_URL",
    "_CLIENT_CERT",
    "_CLIENT_KEY",
    "_CONFIG_DIR",
    "_CREDENTIALS",
    "_CUSTOM_HEADERS",
    "_ENDPOINT",
    "_ENABLE_TELEMETRY",
    "_ENV_FILE",
    "_FEDERATION_RULE_ID",
    "_HOME",
    "_ORGANIZATION",
    "_ORG_ID",
    "_PASSPHRASE",
    "_PASSWORD",
    "_PRIVATE_KEY",
    "_PROFILE",
    "_PROVIDER_MANAGED_BY_HOST",
    "_SECRET",
    "_SECRET_KEY",
    "_SHELL",
    "_SHELL_PREFIX",
    "_TOKEN",
    "_TOKEN_FILE",
    "_UNIX_SOCKET",
    "_USE_ANTHROPIC_AWS",
    "_USE_ANTHROPIC_GOOGLE_CLOUD",
    "_USE_BEDROCK",
    "_USE_FOUNDRY",
    "_USE_GATEWAY",
    "_USE_MANTLE",
    "_USE_VERTEX",
    "_USE_VERTEXAI",
];

const BLOCKED_CONTAINS: &[&str] = &["_API_KEY_", "_CLIENT_CERT_", "_CLIENT_KEY_", "_OAUTH_"];

pub fn validate_profile_env_entry(name: &str, value: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_PROFILE_ENV_NAME_LEN {
        return Err("Environment variable name must be 1 to 128 characters.".to_owned());
    }
    let mut bytes = name.bytes();
    let starts_ok = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_');
    let rest_ok = bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !starts_ok || !rest_ok {
        return Err(format!(
            "{name} isn't a valid environment variable name. Use letters, digits and underscores."
        ));
    }
    let upper = name.to_ascii_uppercase();
    let is_blocked_name = BLOCKED_NAMES.contains(&upper.as_str());
    let is_blocked_prefix = BLOCKED_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix));
    let is_blocked_suffix = BLOCKED_SUFFIXES
        .iter()
        .any(|suffix| upper.ends_with(suffix));
    let is_blocked_part = BLOCKED_CONTAINS.iter().any(|part| upper.contains(part));
    if is_blocked_name || is_blocked_prefix || is_blocked_suffix || is_blocked_part {
        return Err(format!("{name} can't be set on a profile."));
    }
    if value.len() > MAX_PROFILE_ENV_VALUE_LEN {
        return Err(format!(
            "{name} value is too long ({MAX_PROFILE_ENV_VALUE_LEN} bytes at most)."
        ));
    }
    if value.chars().any(|c| c.is_control() && c != '\t') {
        return Err(format!(
            "{name} value can't contain line breaks or control characters."
        ));
    }
    Ok(())
}

pub fn validate_profile_env(env: &BTreeMap<String, String>) -> Result<(), String> {
    if env.len() > MAX_PROFILE_ENV_ENTRIES {
        return Err(format!(
            "A profile can have at most {MAX_PROFILE_ENV_ENTRIES} environment variables."
        ));
    }
    for (name, value) in env {
        validate_profile_env_entry(name, value)?;
    }
    Ok(())
}

pub fn filter_profile_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .filter(|(name, value)| validate_profile_env_entry(name, value).is_ok())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_safe_agent_knobs_and_rejects_auth_path_and_runtime_vars() {
        for (name, value) in [
            ("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "400000"),
            ("CLAUDE_CODE_MAX_CONTEXT_TOKENS", "1000000"),
            ("CLAUDE_CODE_MAX_OUTPUT_TOKENS", "64000"),
            ("CLAUDE_CODE_DISABLE_FAST_MODE", "1"),
            ("CLAUDE_CODE_SUBAGENT_MODEL", "sonnet"),
            ("MAX_THINKING_TOKENS", "16000"),
            ("BASH_DEFAULT_TIMEOUT_MS", "300000"),
            ("MCP_TIMEOUT", "180000"),
            ("ANTHROPIC_MODEL", "opus"),
            ("DISABLE_TELEMETRY", "1"),
            ("CUSTOM_FLAG", ""),
        ] {
            assert_eq!(
                validate_profile_env_entry(name, value),
                Ok(()),
                "expected {name} to be allowed"
            );
        }

        for blocked in [
            "PATH",
            "path",
            "HOME",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "NODE_OPTIONS",
            "MEH_FOR",
            "HTTP_PROXY",
            "https_proxy",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "GROK_HOME",
            "COPILOT_HOME",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "OPENAI_API_KEY",
            "XAI_API_KEY",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "DISABLE_AUTOUPDATER",
            "SHELLOPTS",
            "BASHOPTS",
            "PS4",
            "PROMPT_COMMAND",
            "NODE_PATH",
            "RUSTC_WRAPPER",
            "LESSOPEN",
            "OTEL_EXPORTER_OTLP_ENDPOINT",
            "OTEL_LOG_USER_PROMPTS",
            "CLAUDE_CODE_ENABLE_TELEMETRY",
            "GOOGLE_GENAI_USE_VERTEXAI",
            "ANTHROPIC_IDENTITY_TOKEN_FILE",
        ] {
            assert!(
                validate_profile_env_entry(blocked, "1").is_err(),
                "expected {blocked} to be blocked"
            );
        }

        assert!(validate_profile_env_entry("", "1").is_err());
        assert!(validate_profile_env_entry("1ABC", "1").is_err());
        assert!(validate_profile_env_entry("FOO-BAR", "1").is_err());
        assert!(validate_profile_env_entry("GOOD", "line1\nline2").is_err());
        assert!(validate_profile_env_entry("GOOD", "a\0b").is_err());
    }
}
