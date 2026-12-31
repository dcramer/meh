use meh_proto::profile::{OAuthFlow, OAuthSite};

fn owns(site: &OAuthSite, link: &str) -> bool {
    let rest = link.strip_prefix("https://").unwrap_or_default();
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    site.hosts.iter().any(|its| its == host)
}

pub(super) fn read(site: &OAuthSite, shown: &str) -> Option<(String, Option<String>)> {
    let links = shown.match_indices("https://");
    let mut links = links.filter_map(|(at, _)| shown[at..].split_whitespace().next());
    let page = links.find(|link| owns(site, link))?.to_owned();
    match &site.ends {
        OAuthFlow::WithACodeToPaste { asked_for_with } => {
            shown.contains(&**asked_for_with).then_some((page, None))
        }
        OAuthFlow::WithACodeToEnterThere => find_code(shown).map(|code| (page, Some(code))),
    }
}

fn find_code(text: &str) -> Option<String> {
    let is_code = |word: &&str| {
        let part = |part: &str| {
            let plain = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit();
            (4..=5).contains(&part.len()) && part.chars().all(plain)
        };
        word.split_once('-')
            .is_some_and(|(a, b)| part(a) && part(b))
    };
    text.split_whitespace().find(is_code).map(str::to_owned)
}

const ANY_PROGRAM_SAYS: [&str; 2] = ["error: ", "failed to "];

fn where_it_complains(site: &OAuthSite, text: &str) -> Option<usize> {
    let starts = site.refuses_with.iter().map(String::as_str);
    let starts = starts.chain(ANY_PROGRAM_SAYS);
    starts.filter_map(|start| text.rfind(start)).max()
}

pub(super) fn find_complaint(site: &OAuthSite, text: &str) -> Option<String> {
    let at = where_it_complains(site, text)?;
    let said = text[at..].split_whitespace().collect::<Vec<_>>().join(" ");
    let its = site.refuses_with.iter().filter(|its| its.ends_with(": "));
    let bare = its.filter_map(|its| said.strip_prefix(&**its)).next();
    Some(bare.unwrap_or(&said).to_owned())
}

pub(super) fn asks_again(site: &OAuthSite, text: &str) -> bool {
    let OAuthFlow::WithACodeToPaste { asked_for_with } = &site.ends else {
        return false;
    };
    where_it_complains(site, text).is_some_and(|at| text[at..].contains(&**asked_for_with))
}

pub(super) fn is_about_the_code(complaint: &str) -> bool {
    let said = complaint.to_lowercase().replace("status code", "");
    let mut words = said.split(|c: char| !c.is_alphanumeric() && c != '_');
    words.any(|word| ["code", "invalid_grant"].contains(&word))
}

const MOST_TEXT: usize = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PlainText {
    text: String,
    escape: Escape,
    csi: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Escape {
    #[default]
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

impl PlainText {
    pub(super) fn push(&mut self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        for ch in text.chars() {
            match self.escape {
                Escape::Ground => match ch {
                    '\x1b' => self.escape = Escape::Esc,
                    '\r' => {}
                    '\n' => {
                        self.text.push(' ');
                        self.text.push('\n');
                    }
                    '\t' => self.text.push(' '),
                    '\x08' => {
                        if self.text.ends_with(|c| c != '\n') {
                            self.text.pop();
                        }
                    }
                    c if !c.is_control() => self.text.push(c),
                    _ => {}
                },
                Escape::Esc => match ch {
                    '[' => self.escape = Escape::Csi,
                    ']' => self.escape = Escape::Osc,
                    _ => self.escape = Escape::Ground,
                },
                Escape::Csi => {
                    if ('@'..='~').contains(&ch) {
                        self.finish_csi(ch);
                        self.csi.clear();
                        self.escape = Escape::Ground;
                    } else if self.csi.len() < 64 && ch.is_ascii() {
                        self.csi.push(ch as u8);
                    }
                }
                Escape::Osc => match ch {
                    '\x07' => self.escape = Escape::Ground,
                    '\x1b' => self.escape = Escape::OscEsc,
                    _ => {}
                },
                Escape::OscEsc => {
                    self.escape = if ch == '\\' {
                        Escape::Ground
                    } else {
                        Escape::Osc
                    };
                }
            }
        }
        if self.text.len() > MOST_TEXT {
            let cut = self.text.len() - MOST_TEXT;
            let at = self.text.ceil_char_boundary(cut);
            self.text.drain(..at);
        }
    }

    fn finish_csi(&mut self, final_char: char) {
        match final_char {
            'C' => {
                let count = std::str::from_utf8(&self.csi)
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .min(16);
                for _ in 0..count {
                    self.text.push(' ');
                }
            }
            'H' | 'f' | 'E' | 'B' if !self.text.ends_with('\n') && !self.text.is_empty() => {
                self.text.push(' ');
                self.text.push('\n');
            }
            _ => {}
        }
    }

    pub(super) fn shown(&self) -> &str {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(host: &str, ends: OAuthFlow, refuses_with: &str) -> OAuthSite {
        OAuthSite {
            name: "Example".to_owned(),
            hosts: vec![host.to_owned()],
            ends,
            refuses_with: vec![refuses_with.to_owned()],
        }
    }

    fn paste_site() -> OAuthSite {
        let asked_for_with = "Paste code".to_owned();
        let ends = OAuthFlow::WithACodeToPaste { asked_for_with };
        site("auth.example.com", ends, "Couldn't log in: ")
    }

    fn device_site() -> OAuthSite {
        let ends = OAuthFlow::WithACodeToEnterThere;
        site("device.example.com", ends, "Error logging in")
    }

    #[test]
    fn paste_site_waits_for_the_whole_link_and_prompt() {
        let page = "https://auth.example.com/oauth/authorize?code=true&state=abc";
        let early = "Opening browser to sign in…\nhttps://auth.example.com/oauth/auth";
        assert_eq!(read(&paste_site(), early), None);
        let all =
            format!("If the browser didn't open, visit:\n{page}\n\nPaste code here if prompted > ");
        assert_eq!(read(&paste_site(), &all), Some((page.to_owned(), None)));
        let elsewhere = all.replace("auth.example.com", "auth.example.com.evil.example");
        assert_eq!(read(&paste_site(), &elsewhere), None);
    }

    #[test]
    fn codes_are_read_where_they_are_shown() {
        let shown = "1. Open this link in your browser\n   https://device.example.com/device\n\n\
                     2. Enter this one-time code (expires in 15 minutes)\n   AB12-CD34E\n";
        let page = "https://device.example.com/device".to_owned();
        assert_eq!(
            read(&device_site(), shown),
            Some((page, Some("AB12-CD34E".into())))
        );
    }

    #[test]
    fn bundled_acp_device_code_outputs_parse_with_their_manifest_sites() {
        let site_of = |name: &str| {
            let kept =
                meh_proto::extension::InstalledExtension::without_files(&meh_bundle::package(name));
            let agent = kept.agent_with_an_adapter().unwrap();
            agent.ways().site.unwrap()
        };
        let grok = "\nTo sign in, open this URL in your browser:\n\n  \
                    https://accounts.x.ai/oauth2/device?user_code=ZJJB-H7AC\n\n\
                    Confirm this code in your browser:\n\n  ZJJB-H7AC\n\n\
                    Waiting for authorization...\n";
        assert_eq!(
            read(&site_of("grok"), grok),
            Some((
                "https://accounts.x.ai/oauth2/device?user_code=ZJJB-H7AC".to_owned(),
                Some("ZJJB-H7AC".to_owned()),
            ))
        );
        let copilot = "To authenticate, visit https://github.com/login/device and enter code 5794-2363\n\
                       Waiting for authorization...\n";
        assert_eq!(
            read(&site_of("copilot"), copilot),
            Some((
                "https://github.com/login/device".to_owned(),
                Some("5794-2363".to_owned()),
            ))
        );
    }

    #[test]
    fn a_refused_code_says_so_in_the_agents_own_words() {
        let shown = "Paste code here if prompted > Couldn't log in: That code wasn't accepted.\n";
        assert_eq!(
            find_complaint(&paste_site(), shown).unwrap(),
            "That code wasn't accepted."
        );
        assert_eq!(find_complaint(&paste_site(), "Logged in."), None);
        let shown = "Error logging in with device code: it expired\n";
        assert_eq!(
            find_complaint(&device_site(), shown).as_deref(),
            Some(shown.trim())
        );
        assert_eq!(find_complaint(&paste_site(), shown), None);
    }

    #[test]
    fn only_words_about_the_code_refuse_it() {
        for refused in [
            "That code wasn't accepted.",
            "error: invalid_grant",
            "Invalid code, copy all of it",
        ] {
            assert!(is_about_the_code(refused), "{refused}");
        }
        for else_wrong in [
            "Request failed with status code 503",
            "error: connection refused",
            "failed to write to the keychain",
            "This account has no plan",
        ] {
            assert!(!is_about_the_code(else_wrong), "{else_wrong}");
        }
    }

    #[test]
    fn it_only_asks_again_after_it_complained() {
        let echoed = "abc123\nPaste code here if prompted > ";
        assert!(!asks_again(&paste_site(), echoed));
        let again = format!("Couldn't log in: That code is wrong.\n{echoed}");
        assert!(asks_again(&paste_site(), &again));
        assert!(!asks_again(&device_site(), &again));
    }

    #[test]
    fn plain_text_strips_ansi_and_osc_from_terminal_output() {
        let mut plain = PlainText::default();
        plain.push(b"\x1b]0;Sign in\x07\x1b[36mhttps://auth.example.com/o/oauth2/auth?a=1");
        plain.push(b"&state=xyz\x1b[0m\r\nThen\x1b[1CPaste code:");
        assert_eq!(
            read(&paste_site(), plain.shown()),
            Some((
                "https://auth.example.com/o/oauth2/auth?a=1&state=xyz".to_owned(),
                None
            ))
        );
    }
}
