use crate::api::views::PageFiles;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_proto::ui::html_page::Theme;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;

pub type Style = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub policy: String,
    pub html: String,
}

pub struct DocumentOptions<'a> {
    pub head: &'a str,
    pub theme: Theme,
    pub style: &'a Style,
    pub state: Option<&'a Value>,
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

fn script_text(code: &str) -> String {
    let code = code.replace("\r\n", "\n").replace(['\r', '\0'], "\n");
    let mut safe = String::with_capacity(code.len());
    let mut rest = code.as_str();
    while let Some(at) = rest.find('<') {
        let (head, from) = rest.split_at(at);
        safe.push_str(head);
        let begins = |with: &str| {
            let its = from.get(..with.len());
            its.is_some_and(|its| its.eq_ignore_ascii_case(with))
        };
        let ends_it = ["</script", "<script", "<!--"].into_iter().any(begins);
        safe.push_str(if ends_it { "\\x3c" } else { "<" });
        rest = &from[1..];
    }
    safe.push_str(rest);
    safe
}

fn hash(script: &str) -> String {
    format!("'sha256-{}'", STANDARD.encode(Sha256::digest(script)))
}

fn policy(scripts: [&str; 2]) -> String {
    [
        "default-src 'none'",
        &format!("script-src {}", scripts.map(hash).join(" ")),
        "style-src 'unsafe-inline'",
        "img-src data: blob:",
        "media-src data: blob:",
        "font-src data:",
        "connect-src 'none'",
        "frame-src 'none'",
        "worker-src 'none'",
        "form-action 'none'",
        "base-uri 'none'",
        "sandbox allow-scripts",
    ]
    .join("; ")
}

fn script_in(head: &str) -> &str {
    let (_, from) = head.split_once("<script>").unwrap_or_default();
    from.split_once("</script>").unwrap_or_default().0
}

impl PageFiles {
    pub fn document(&self, options: &DocumentOptions) -> Document {
        let DocumentOptions {
            head,
            theme,
            style,
            state,
        } = options;
        let code = script_text(&self.code);
        let style = style.iter().map(|(name, its)| format!("{name}:{its};"));
        let style: String = style.collect();
        let scheme = match theme {
            Theme::Dark => "dark",
            Theme::Light => "light",
        };
        let state = state.map(|its| {
            let its = escaped(&its.to_string());
            format!("<meta name=\"meh-state\" content=\"{its}\">")
        });
        let html = format!(
            "<!doctype html><html data-theme=\"{scheme}\" style=\"color-scheme:{scheme};{}\">\
             <meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">\
             {}{head}<script type=\"module\">{code}</script>{}",
            escaped(&style),
            state.unwrap_or_default(),
            self.html,
        );
        Document {
            policy: policy([script_in(head), &code]),
            html,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn document(html: &str, code: &str, state: Option<&Value>) -> Document {
        let files = PageFiles {
            html: html.into(),
            code: code.into(),
        };
        let style = Style::from([("--meh-text".to_owned(), "#fff".to_owned())]);
        files.document(&DocumentOptions {
            head: "<style></style><script>guards()</script>",
            theme: Theme::Dark,
            style: &style,
            state,
        })
    }

    #[test]
    fn only_the_guard_and_the_page_script_may_run() {
        let its = document("<script>another()</script>", "draws()", None);
        let scripts = format!("script-src {} {};", hash("guards()"), hash("draws()"));
        assert!(its.policy.contains(&scripts), "{}", its.policy);
        for never in ["unsafe-eval", "nonce", "allow-same-origin", "allow-forms"] {
            assert!(!its.policy.contains(never), "{never}");
        }
        assert_eq!(its.policy.matches("unsafe-inline").count(), 1);
        let at = |what: &str| its.html.find(what).unwrap();
        assert!(at("guards()") < at("draws()") && at("draws()") < at("another()"));
    }

    #[test]
    fn code_cannot_close_its_script_and_is_hashed_as_the_browser_reads_it() {
        let its = document("", "a = '</SCRIPT><!--<script>';\r\nif (b<c) d()", None);
        let code = "a = '\\x3c/SCRIPT>\\x3c!--\\x3cscript>';\nif (b<c) d()";
        assert!(its.html.contains(&format!(">{code}</script>")));
        assert!(its.policy.contains(&hash(code)));
    }

    #[test]
    fn saved_state_stays_inside_its_attribute() {
        let state = json!({"at": "\"><script>x()</script>&amp;"});
        let its = document("", "", Some(&state));
        let from = its
            .html
            .split_once("name=\"meh-state\" content=\"")
            .unwrap()
            .1;
        let its = from.split_once("\">").unwrap().0;
        assert!(!its.contains('<') && !its.contains('"'), "{its}");
        let read = its.replace("&quot;", "\"").replace("&lt;", "<");
        let read = read.replace("&amp;", "&");
        assert_eq!(serde_json::from_str::<Value>(&read).unwrap(), state);
    }
}
