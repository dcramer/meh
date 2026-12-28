use super::guard::SANDBOX_EXEC_BIN;
use crate::timed_command::answer_within;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    process::Command,
    time::Duration,
};
use tokio::sync::OnceCell;

const CMD_TIMEOUT: Duration = Duration::from_secs(5);
const SYSTEM_ROOTS_KEYCHAIN: &str = "/System/Library/Keychains/SystemRootCertificates.keychain";
const ANCHORS_PLIST: &str =
    "/System/Library/Security/Certificates.bundle/Contents/Resources/Anchors.plist";
const SECURITY_EXEC_PROFILE: &str = "(version 1)(deny default)\
(allow process-exec* sysctl-read)\
(allow file-read* (literal \"/\") (literal \"/dev/null\") (subpath \"/System\") (subpath \"/usr\"))\
(allow mach-lookup (global-name \"com.apple.SecurityServer\"))";
const EMPTY_HOME: &str = "/var/empty";
const APPLE_SSL_POLICY_OID: &str = "1.2.840.113635.100.1.3";
const PEM_BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const PEM_END: &str = "-----END CERTIFICATE-----";

static SYSTEM_ROOT_CERTS: OnceCell<String> = OnceCell::const_new();

#[derive(Deserialize)]
struct Anchor {
    #[serde(rename = "type")]
    whose: String,
    #[serde(default)]
    oids: Vec<String>,
    sha2: String,
}

impl Anchor {
    fn is_trusted_for_tls(&self) -> bool {
        let mut stripped = self
            .oids
            .iter()
            .map(|oid| oid.strip_prefix(APPLE_SSL_POLICY_OID));
        let matches_oid =
            |rest: Option<&str>| rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
        self.whose == "system" && (self.oids.is_empty() || stripped.any(matches_oid))
    }
}

fn err_string(error: impl ToString) -> String {
    error.to_string()
}

async fn run_command(program: &str, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(program);
    command.args(args).env_clear().env("HOME", EMPTY_HOME);
    let output = answer_within(CMD_TIMEOUT, command).await;
    let output = output
        .ok_or_else(|| format!("{program} doesn't answer"))?
        .map_err(err_string)?;
    match output.status.success() {
        true => String::from_utf8(output.stdout).map_err(err_string),
        false => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
    }
}

fn parse_tls_anchor_hashes(anchors_json: &str) -> serde_json::Result<BTreeSet<String>> {
    let groups: BTreeMap<String, Vec<Anchor>> = serde_json::from_str(anchors_json)?;
    let trusted = groups
        .into_values()
        .flatten()
        .filter(Anchor::is_trusted_for_tls);
    Ok(trusted.map(|anchor| anchor.sha2.to_lowercase()).collect())
}

fn cert_sha256_hex(pem_body: &str) -> Option<String> {
    let b64: String = pem_body.split_whitespace().collect();
    let der = STANDARD.decode(b64).ok()?;
    let digest = Sha256::digest(der);
    Some(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn filter_pem_certificates(trusted_hashes: &BTreeSet<String>, pem_bundle: &str) -> String {
    let certs = pem_bundle
        .split(PEM_BEGIN)
        .filter_map(|chunk| chunk.split_once(PEM_END));
    let matched = certs.filter(|(body, _)| {
        cert_sha256_hex(body).is_some_and(|hash| trusted_hashes.contains(&hash))
    });
    matched
        .map(|(body, _)| format!("{PEM_BEGIN}{body}{PEM_END}\n"))
        .collect()
}

async fn load_system_root_certs() -> Result<String, String> {
    let find_args = [
        "/usr/bin/security",
        "find-certificate",
        "-a",
        "-p",
        SYSTEM_ROOTS_KEYCHAIN,
    ];
    let mut sandbox_args = vec!["-p", SECURITY_EXEC_PROFILE];
    sandbox_args.extend(find_args);
    let plutil_args = ["-convert", "json", "-o", "-", ANCHORS_PLIST];
    let (roots_pem, anchors_json) = tokio::try_join!(
        run_command(SANDBOX_EXEC_BIN, &sandbox_args),
        run_command("/usr/bin/plutil", &plutil_args)
    )?;
    let filtered = filter_pem_certificates(
        &parse_tls_anchor_hashes(&anchors_json).map_err(err_string)?,
        &roots_pem,
    );
    match filtered.is_empty() {
        true => Err("macOS trusts none that meh can read".to_owned()),
        false => Ok(filtered),
    }
}

pub async fn system_root_certificates() -> Option<&'static str> {
    match SYSTEM_ROOT_CERTS
        .get_or_try_init(load_system_root_certs)
        .await
    {
        Ok(certs) => Some(certs),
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
    fn filters_system_root_certificates_to_tls_trusted_anchors() {
        let cert = |name: &str| format!("{PEM_BEGIN}\n{}\n{PEM_END}\n", STANDARD.encode(name));
        let anchor = |name: &str, whose: &str, oids: &[&str]| {
            let hash = cert_sha256_hex(&STANDARD.encode(name))
                .unwrap()
                .to_uppercase();
            serde_json::json!({"type": whose, "oids": oids, "sha2": hash})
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
        let roots: String = all.map(cert).concat();
        let trusted = parse_tls_anchor_hashes(&anchors.to_string()).unwrap();
        let expected = ["for all", "for sites too"].map(cert).concat();
        assert_eq!(filter_pem_certificates(&trusted, &roots), expected);
    }
}
