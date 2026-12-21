use super::Bench;
use crate::gateway::{Keep, base::secrets::SecretId, save::While, shared::github::whose};
use meh_link::shared::{GITHUB, SignedIn};
use serde_json::json;

impl Bench {
    pub fn is_in_github(&self, who: &str, number: u32, ends_ms: u64) {
        let state = self.gateway.index().state;
        let account = state.extensions[GITHUB].account().unwrap();
        let client = json!({
            "id": "", "secret": null, "sends_secret_in_body": false,
            "token_endpoint": account.token(), "revocation_endpoint": null,
        });
        let tokens = json!({
            "access": format!("gho-{number}"), "refresh": format!("ghr-{number}"),
            "ends_ms": ends_ms,
        });
        let session = json!({
            "server": "https://github.com", "who": who, "scope": "repo workflow",
            "made_for": account, "client": client, "tokens": tokens,
        });
        let signed_in = SignedIn {
            installation: state.installation(GITHUB),
            since_ms: 1,
            is_over: false,
        };
        let saved = self.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    let id = whose().extension().expect("it's an extension");
                    state.accounts.insert(id, signed_in);
                    Ok(())
                })?;
                let whose = whose();
                let id = SecretId::SignIn { whose };
                Ok(step.secrets().set(&id, session.to_string(), None)?)
            })
        });
        saved.unwrap();
    }
}
