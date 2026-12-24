use super::Bench;
use crate::gateway::{Keep, base::secrets::SecretId, save::While};
use meh_link::shared::{GITHUB, SignedIn};
use meh_proto::extension::ExtensionId;
use serde_json::json;

impl Bench {
    pub fn is_in_github(&self, who: &str, number: u32, ends_ms: u64) {
        self.is_signed_in_to(GITHUB, who, number, ends_ms);
    }

    pub fn is_signed_in_to(&self, extension: &str, who: &str, number: u32, ends_ms: u64) {
        let state = self.gateway.index().state;
        let account = state.extensions[extension].account().unwrap();
        let scopes: Vec<_> = account.scopes().collect();
        let client = json!({
            "id": "", "secret": null, "sends_secret_in_body": false,
            "token_endpoint": account.token(), "revocation_endpoint": null,
        });
        let tokens = json!({
            "access": format!("gho-{number}"), "refresh": format!("ghr-{number}"),
            "ends_ms": ends_ms,
        });
        let session = json!({
            "server": format!("https://{}", account.signs_in_at()), "who": who,
            "scope": scopes.join(" "),
            "made_for": account, "client": client, "tokens": tokens,
        });
        let signed_in = SignedIn {
            installation: state.installation(extension),
            since_ms: number.into(),
            is_over: false,
        };
        let id: ExtensionId = extension.parse().unwrap();
        let saved = self.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    state.accounts.insert(id, signed_in);
                    Ok(())
                })?;
                let id = SecretId::SignIn { whose: id.into() };
                Ok(step.secrets().set(&id, session.to_string(), None)?)
            })
        });
        saved.unwrap();
    }
}
