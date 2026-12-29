use meh_daemon_common::migrate::Failure;
use rusqlite::{OptionalExtension as _, Transaction, params};
use serde::Deserialize;
use serde_json::json;

const BEFORE: &str = "github";
const NOW: &str = "account/github";

#[derive(Deserialize)]
struct Before {
    who: String,
    access: String,
    refresh: Option<String>,
    ends_ms: Option<u64>,
    #[serde(default)]
    is_over: bool,
}

pub fn githubs_own_is_its_extensions(tx: &Transaction) -> Result<(), Failure> {
    let all = "SELECT value, since_ms FROM secrets WHERE name = ?1";
    let kept = tx.query_row(all, [BEFORE], |row| <(String, Option<i64>)>::try_from(row));
    let Some((kept, since_ms)) = kept.optional()? else {
        return Ok(());
    };
    let Ok(before) = serde_json::from_str::<Before>(&kept) else {
        tx.execute("DELETE FROM secrets WHERE name = ?1", [BEFORE])?;
        return Ok(());
    };
    let tokens = (!before.is_over).then(
        || json!({"access": before.access, "refresh": before.refresh, "ends_ms": before.ends_ms}),
    );
    let token = "https://github.com/login/oauth/access_token";
    let session = json!({
        "server": "https://github.com",
        "who": before.who,
        "since_ms": since_ms,
        "scope": "repo workflow",
        "made_for": {
            "authorize": "https://github.com/login/oauth/authorize",
            "token": token,
            "client": "",
            "scopes": ["repo", "workflow"],
            "who": {"url": "https://api.github.com/user", "at": "/login"},
            "hosts": {
                "github.com": "Basic x-access-token",
                "api.github.com": "Bearer",
                "uploads.github.com": "Bearer",
            },
        },
        "client": {
            "id": "",
            "secret": null,
            "sends_secret_in_body": false,
            "token_endpoint": token,
            "revocation_endpoint": null,
        },
        "tokens": tokens,
    });
    let moved = "UPDATE secrets SET name = ?2, value = ?3 WHERE name = ?1";
    tx.execute(moved, [BEFORE, NOW, &session.to_string()])?;
    let since_ms = since_ms.unwrap_or_default();
    let row = match before.is_over {
        true => json!({"since_ms": since_ms, "is_over": true}),
        false => json!({"since_ms": since_ms}),
    };
    tx.execute(
        "INSERT INTO settings (kind, id, json) VALUES ('account', 'github', ?1)",
        params![row.to_string()],
    )?;
    Ok(())
}
