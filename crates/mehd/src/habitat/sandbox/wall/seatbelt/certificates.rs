use super::guard::PUTS_IT_BEHIND;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    process::Stdio,
    time::Duration,
};
use tokio::{process::Command, sync::OnceCell, time::timeout};

const WITHIN: Duration = Duration::from_secs(5);
const ROOTS: &str = "/System/Library/Keychains/SystemRootCertificates.keychain";
const WHAT_THEY_ARE_FOR: &str =
    "/System/Library/Security/Certificates.bundle/Contents/Resources/Anchors.plist";
const READS_NO_OTHER_KEYCHAIN_AND_ASKS_NOBODY: &str = "(version 1)(deny default)\
(allow process-exec* sysctl-read)\
(allow file-read* (literal \"/\") (literal \"/dev/null\") (subpath \"/System\") (subpath \"/usr\"))\
(allow mach-lookup (global-name \"com.apple.SecurityServer\"))";
const NOBODYS: &str = "/var/empty";
const FOR_SITES: &str = "1.2.840.113635.100.1.3";
const BEGINS: &str = "-----BEGIN CERTIFICATE-----";
const ENDS: &str = "-----END CERTIFICATE-----";

static OF_THIS_MAC: OnceCell<String> = OnceCell::const_new();

#[derive(Deserialize)]
struct Anchor {
    #[serde(rename = "type")]
    whose: String,
    #[serde(default)]
    oids: Vec<String>,
    sha2: String,
}

impl Anchor {
    fn is_for_sites(&self) -> bool {
        let mut only_for = self.oids.iter().map(|oid| oid.strip_prefix(FOR_SITES));
        let is_it =
            |rest: Option<&str>| rest.is_some_and(|it| it.is_empty() || it.starts_with('.'));
        self.whose == "system" && (self.oids.is_empty() || only_for.any(is_it))
    }
}

fn say(error: impl ToString) -> String {
    error.to_string()
}

async fn said_by(program: &str, with: &[&str]) -> Result<String, String> {
    let mut asks = Command::new(program);
    asks.args(with)
        .env_clear()
        .env("HOME", NOBODYS)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let said = timeout(WITHIN, asks.output()).await;
    let said = said
        .map_err(|_| format!("{program} doesn't answer"))?
        .map_err(say)?;
    match said.status.success() {
        true => String::from_utf8(said.stdout).map_err(say),
        false => Err(String::from_utf8_lossy(&said.stderr).trim().to_owned()),
    }
}

fn trusted_for_sites(anchors: &str) -> serde_json::Result<BTreeSet<String>> {
    let all: BTreeMap<String, Vec<Anchor>> = serde_json::from_str(anchors)?;
    let its = all.into_values().flatten().filter(Anchor::is_for_sites);
    Ok(its.map(|anchor| anchor.sha2.to_lowercase()).collect())
}

fn sum_of(certificate: &str) -> Option<String> {
    let lines: String = certificate.split_whitespace().collect();
    let bytes = STANDARD.decode(lines).ok()?;
    let sum = Sha256::digest(bytes);
    Some(sum.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn only(trusted: &BTreeSet<String>, roots: &str) -> String {
    let all = roots.split(BEGINS).filter_map(|its| its.split_once(ENDS));
    let its = all.filter(|(root, _)| sum_of(root).is_some_and(|sum| trusted.contains(&sum)));
    its.map(|(root, _)| format!("{BEGINS}{root}{ENDS}\n"))
        .collect()
}

async fn read() -> Result<String, String> {
    let find = ["/usr/bin/security", "find-certificate", "-a", "-p", ROOTS];
    let mut behind = vec!["-p", READS_NO_OTHER_KEYCHAIN_AND_ASKS_NOBODY];
    behind.extend(find);
    let as_json = ["-convert", "json", "-o", "-", WHAT_THEY_ARE_FOR];
    let (roots, anchors) = tokio::try_join!(
        said_by(PUTS_IT_BEHIND, &behind),
        said_by("/usr/bin/plutil", &as_json)
    )?;
    let its = only(&trusted_for_sites(&anchors).map_err(say)?, &roots);
    match its.is_empty() {
        true => Err("macOS trusts none that meh can read".to_owned()),
        false => Ok(its),
    }
}

pub async fn that_macos_trusts() -> Option<&'static str> {
    match OF_THIS_MAC.get_or_try_init(read).await {
        Ok(its) => Some(its),
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't give a sandbox macOS's root certificates");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_trusts_only_what_macos_trusts_for_sites() {
        let root = |name: &str| format!("{BEGINS}\n{}\n{ENDS}\n", STANDARD.encode(name));
        let anchor = |name: &str, whose: &str, oids: &[&str]| {
            let sum = sum_of(&STANDARD.encode(name)).unwrap().to_uppercase();
            serde_json::json!({"type": whose, "oids": oids, "sha2": sum})
        };
        let anchors = serde_json::json!({
            "1": [anchor("for all", "system", &[])],
            "2": [
                anchor("for sites too", "system", &["1.2.840.113635.100.1.2", "1.2.840.113635.100.1.3.1"]),
                anchor("for sites too", "platform", &["1.2.840.113635.100.1.18"]),
            ],
            "3": [anchor("for programs", "system", &["1.2.840.113635.100.1.16", "1.2.840.113635.100.1.30"])],
            "4": [anchor("for tests", "test-system", &[])],
        });
        let all = [
            "for all",
            "for sites too",
            "for programs",
            "for tests",
            "gone",
        ];
        let roots: String = all.map(root).concat();
        let trusted = trusted_for_sites(&anchors.to_string()).unwrap();
        let given = ["for all", "for sites too"].map(root).concat();
        assert_eq!(only(&trusted, &roots), given);
    }
}
