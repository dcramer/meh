use crate::{
    look::look,
    setup::{Setup, Step, terminal_box},
    shell::Shell,
    terminal::Terminal,
    ui::{self, Weight, busy, field, text},
};
use gpui_kit::*;
use meh_client::harness::{Ends, Site, about};
use meh_link::api::profiles::StartAgentSignIn;
use meh_proto::{id::DeviceId, profile::Harness};

fn owns(site: &Site, link: &str) -> bool {
    let rest = link.strip_prefix("https://").unwrap_or_default();
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    site.hosts.contains(&host)
}

fn read(site: &Site, shown: &str) -> Option<(String, Option<String>)> {
    let links = shown.match_indices("https://");
    let mut links = links.filter_map(|(at, _)| find_link(&shown[at..]));
    let page = links.find(|link| owns(site, link))?;
    match site.ends {
        Ends::WithACodeToPaste { asked_for_with } => {
            shown.contains(asked_for_with).then_some((page, None))
        }
        Ends::WithACodeToEnterThere => find_code(shown).map(|code| (page, Some(code))),
    }
}

pub struct Handoff {
    terminal: Entity<Terminal>,
    site: &'static Site,
    page: Option<String>,
    code: Option<String>,
    sent: bool,
    show_terminal: bool,
}

impl Handoff {
    pub fn has_page(&self) -> bool {
        self.page.is_some()
    }

    pub fn sent_a_code(&self) -> bool {
        self.sent && self.code.is_none()
    }

    pub fn close(&self, cx: &App) {
        self.terminal.read(cx).close();
    }
}

impl Shell {
    pub fn handoff(&mut self) -> Option<&mut Handoff> {
        match &mut self.setup.as_mut()?.step {
            Step::Profile(adding) => adding.handoff(),
            _ => None,
        }
    }

    pub fn hand_off(
        &mut self,
        harness: Harness,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
        keep: impl FnOnce(&mut Self, Result<Handoff, String>, &mut Context<Self>) + 'static,
        done: impl Fn(&mut Self, Option<String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(link) = self.link(cx) else { return };
        let profile = self.signing_in_again();
        let site = &about(harness).site;
        let asked = link.ask(StartAgentSignIn {
            device: worker,
            harness,
            profile,
        });
        self.ask_either(asked, window, cx, move |shell, started, window, cx| {
            let terminal = match started {
                Ok(its) => cx.new(|cx| Terminal::new(link, worker, its.terminal, cx)),
                Err(error) => return keep(shell, Err(error), cx),
            };
            let mut over = false;
            cx.observe_in(&terminal, window, move |shell, terminal, window, cx| {
                if terminal.read(cx).closed {
                    if !std::mem::replace(&mut over, true) {
                        let complaint = find_complaint(site, &terminal.read(cx).text_shown());
                        done(shell, complaint, window, cx);
                    }
                } else {
                    shell.read_handoff(window, cx);
                }
                cx.notify();
            })
            .detach();
            let handoff = Handoff {
                terminal,
                site,
                page: None,
                code: None,
                sent: false,
                show_terminal: false,
            };
            keep(shell, Ok(handoff), cx);
        });
        cx.notify();
    }

    fn read_handoff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(handoff) = self.handoff().filter(|handoff| handoff.page.is_none()) else {
            return;
        };
        let shown = handoff.terminal.read(cx).text_shown();
        let Some((page, code)) = read(handoff.site, &shown) else {
            return;
        };
        cx.open_url(&page);
        let pastes = code.is_none();
        (handoff.page, handoff.code) = (Some(page), code);
        if pastes && let Some(Setup { field, .. }) = &self.setup {
            field
                .clone()
                .update(cx, |field, cx| field.focus(window, cx));
        }
    }

    pub fn send_code(&mut self, code: &str, cx: &mut Context<Self>) {
        if let Some(handoff) = self.handoff().filter(|handoff| !handoff.sent)
            && handoff.page.is_some()
            && handoff.code.is_none()
            && !code.is_empty()
        {
            handoff.sent = true;
            handoff.terminal.read(cx).enter(code);
        }
        cx.notify();
    }

    pub fn render_handoff(
        &self,
        handoff: Option<&Handoff>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut content = vec![];
        let (mut buttons, mut left) = (vec![], None);
        let typed = self.setup.as_ref().map(|setup| &setup.field);
        if let (Some(handoff), Some(typed)) = (handoff, typed) {
            match (&handoff.page, &handoff.code) {
                (None, _) => content.push(busy("Getting the page to sign in on", cx)),
                (Some(_), Some(code)) => {
                    let words = "Sign in on the page that just opened in your browser, and enter this code there.";
                    content.push(text(words, cx).into_any_element());
                    content.push(self.command_box(code.clone(), cx));
                    content.push(busy("Waiting for you to finish there", cx));
                }
                (Some(_), None) if handoff.sent => content.push(busy("Checking the code", cx)),
                (Some(_), None) => {
                    let words = "Sign in on the page that just opened in your browser. It ends with a code.";
                    content.push(text(words, cx).into_any_element());
                    content.push(field("Code", typed, cx));
                }
            }
            if handoff.show_terminal && (handoff.page.is_none() || handoff.sent) {
                content.push(terminal_box(handoff.terminal.clone()));
            }
            if let Some(page) = handoff.page.clone().filter(|_| !handoff.sent) {
                let again = ui::button("open-page", "Open the page again", Weight::Quiet, cx);
                let again = again.on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page)));
                left = Some(again.into_any_element());
                if handoff.code.is_none() {
                    let ready = !typed.read(cx).value().trim().is_empty();
                    buttons.push(self.next_button("Continue", ready, cx));
                }
            } else {
                let label = if handoff.show_terminal {
                    "Hide the terminal"
                } else {
                    "Show the terminal"
                };
                let show = ui::button("terminal", label, Weight::Quiet, cx)
                    .text_color(look(cx).quiet)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        if let Some(handoff) = shell.handoff() {
                            handoff.show_terminal = !handoff.show_terminal;
                        }
                        cx.notify();
                    }));
                left = Some(show.into_any_element());
            }
        } else {
            content.push(busy("Getting the page to sign in on", cx));
        }
        content.push(self.foot(left, buttons, cx));
        content
    }
}

fn find_link(text: &str) -> Option<String> {
    let start = text.find("https://")?;
    let mut link = String::new();
    for line in text[start..].lines() {
        let part = line.split_whitespace().next().unwrap_or_default();
        link.push_str(part);
        if part.len() < line.len() || part.is_empty() {
            break;
        }
    }
    Some(link)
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

fn find_complaint(site: &Site, text: &str) -> Option<String> {
    let starts = site.refuses_with.iter().chain(&ANY_PROGRAM_SAYS);
    let at = starts.filter_map(|start| text.rfind(start)).max()?;
    let said = text[at..].split_whitespace().collect::<Vec<_>>().join(" ");
    let its = site.refuses_with.iter().filter(|its| its.ends_with(": "));
    let bare = its.filter_map(|its| said.strip_prefix(its)).next();
    Some(bare.unwrap_or(&said).to_owned())
}

#[cfg(test)]
mod tests {
    use super::find_link;
    use meh_proto::profile::Harness;

    fn read(harness: Harness, shown: &str) -> Option<(String, Option<String>)> {
        super::read(&super::about(harness).site, shown)
    }

    fn find_complaint(harness: Harness, shown: &str) -> Option<String> {
        super::find_complaint(&super::about(harness).site, shown)
    }

    #[test]
    fn a_link_is_found_even_when_its_broken_up() {
        assert_eq!(
            find_link("Open https://a.dev/x?y  now\nhi").as_deref(),
            Some("https://a.dev/x?y")
        );
        assert_eq!(
            find_link("https://a.dev/long\ner/path   \nnext").as_deref(),
            Some("https://a.dev/longer/path")
        );
        assert_eq!(find_link("nothing here"), None);
    }

    #[test]
    fn claude_waits_for_the_whole_link() {
        let page = "https://claude.ai/oauth/authorize?code=true&client_id=9d1c&state=abc";
        let early = "Opening browser to sign in…\nhttps://claude.ai/oauth/auth";
        assert_eq!(read(Harness::ClaudeCode, early), None);
        let all =
            format!("If the browser didn't open, visit:\n{page}\n\nPaste code here if prompted > ");
        assert_eq!(
            read(Harness::ClaudeCode, &all),
            Some((page.to_owned(), None))
        );
        let elsewhere = all.replace("claude.ai", "claude.ai.evil.example");
        assert_eq!(read(Harness::ClaudeCode, &elsewhere), None);
    }

    #[test]
    fn google_waits_for_a_code_to_be_pasted() {
        let page = "https://accounts.google.com/o/oauth2/auth?client_id=1&state=abc";
        let shown = format!("See https://antigravity.google/terms\n\n  {page}\n");
        assert_eq!(read(Harness::Antigravity, &shown), None);
        let all = format!(
            "{shown}\nThen paste the authorization code, or the full URL of the page you land on, \
             and press Enter:"
        );
        assert_eq!(
            read(Harness::Antigravity, &all),
            Some((page.to_owned(), None))
        );
        let elsewhere = all.replace("accounts.google.com", "accounts.google.com.evil.example");
        assert_eq!(read(Harness::Antigravity, &elsewhere), None);
    }

    #[test]
    fn codes_are_read_where_they_are_shown() {
        let codex = "1. Open this link in your browser\n   https://auth.openai.com/codex/device\n\n\
                     2. Enter this one-time code (expires in 15 minutes)\n   AB12-CD34E\n";
        let page = "https://auth.openai.com/codex/device".to_owned();
        assert_eq!(
            read(Harness::Codex, codex),
            Some((page, Some("AB12-CD34E".into())))
        );
    }

    #[test]
    fn a_refused_code_says_so_in_the_agents_own_words() {
        let shown = "Paste code here if prompted > Couldn't log in: That code wasn't accepted.\n";
        let complaint = |shown| find_complaint(Harness::ClaudeCode, shown);
        assert_eq!(complaint(shown).unwrap(), "That code wasn't accepted.");
        assert_eq!(complaint("Logged in."), None);
        let shown = "Error logging in with device code: it expired\n";
        let complaint = find_complaint(Harness::Codex, shown);
        assert_eq!(complaint.as_deref(), Some(shown.trim()));
        assert_eq!(find_complaint(Harness::ClaudeCode, shown), None);
    }
}
