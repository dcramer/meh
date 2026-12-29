#[cfg(test)]
mod tests;

use meh_link::{address::is_usual, listen::leads_near};
use url::Url;

const LONGEST: usize = 200;
const LONGEST_HOST: usize = 75;
const LONGEST_LABEL: usize = 63;
const SHORTEST_KEY: usize = 12;
const SHORTEST_HEX_KEY: usize = 16;
const KEY_PREFIXES: [&str; 10] = [
    "sk-",
    "sk_",
    "pk_",
    "rk_",
    "ghp_",
    "gho_",
    "github_pat_",
    "xox",
    "akia",
    "eyj",
];

const ISNT_PLAIN: &str = "only a plain https address can be added this way, such as \
     https://mcp.example.com/mcp: no command, port, user, query or fragment, and no more than 200 \
     characters. The person can add anything else themselves, under Settings > Connectors";
const ISNT_PUBLIC: &str = "an address on this computer or the local network can't be added this \
     way. The person can add it themselves, under Settings > Connectors";
const HAS_A_KEY: &str = "that address seems to have a key in it, so meh didn't keep it. The person \
     can add it themselves, under Settings > Connectors, where it doesn't go through you. Don't \
     repeat it";

pub fn read(typed: &str) -> Result<Url, &'static str> {
    let url = Url::parse(typed.trim()).map_err(|_| ISNT_PLAIN)?;
    let is_bare = url.query().is_none() && url.fragment().is_none();
    let host = url.host_str().unwrap_or_default();
    let labels_fit = host
        .split('.')
        .all(|label| (1..=LONGEST_LABEL).contains(&label.len()));
    let is_short = url.as_str().len() <= LONGEST && host.len() <= LONGEST_HOST;
    if url.scheme() == "https" && leads_near(url.as_str()) {
        return Err(ISNT_PUBLIC);
    }
    if has_key(&url) {
        return Err(HAS_A_KEY);
    }
    let is_plain = is_bare && labels_fit && is_short && !url.path().contains(['%', '\\']);
    match is_usual(&url) && is_plain {
        true => Ok(url),
        false => Err(ISNT_PLAIN),
    }
}

fn has_key(url: &Url) -> bool {
    let has_user = !url.username().is_empty() || url.password().is_some();
    let host = url.host_str().unwrap_or_default().split('.');
    let path = url
        .path()
        .split(['/', '.', '~', '=', ':', ',', ';', '@', '+']);
    has_user || host.chain(path).any(looks_like_key)
}

fn looks_like_key(part: &str) -> bool {
    let lower = part.to_ascii_lowercase();
    if KEY_PREFIXES.iter().any(|its| lower.starts_with(its)) {
        return true;
    }
    let joined: String = lower.chars().filter(char::is_ascii_alphanumeric).collect();
    let is_hex = joined.bytes().all(|byte| byte.is_ascii_hexdigit());
    let has_digits = joined.bytes().any(|byte| byte.is_ascii_digit());
    if is_hex && has_digits && joined.len() >= SHORTEST_HEX_KEY {
        return true;
    }
    let mut runs = part.split(|c: char| !c.is_ascii_alphanumeric());
    runs.any(is_random)
}

fn is_random(run: &str) -> bool {
    let digits = run.bytes().filter(u8::is_ascii_digit).count();
    let changes = run.as_bytes().windows(2).filter(|pair| {
        let kind = |byte: u8| (byte.is_ascii_digit(), byte.is_ascii_uppercase());
        kind(pair[0]) != kind(pair[1])
    });
    run.len() >= SHORTEST_KEY && (digits >= 3 || changes.count() >= 5) || run.len() >= 32
}
