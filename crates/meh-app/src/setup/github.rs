use super::{Setup, Step};
use crate::{
    shell::Shell,
    ui::{self, Weight, busy, text},
};
use gpui_kit::*;
use meh_link::api::{GitHub, GitHubStarted};

pub struct SigningIn {
    started: Option<GitHubStarted>,
    last_trouble: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Went {
    On,
    Well,
    Wrong(String),
}

impl SigningIn {
    fn new(github: &GitHub) -> Self {
        Self {
            started: None,
            last_trouble: github.trouble.clone(),
        }
    }

    pub fn github_changed(&mut self, github: &GitHub) -> Went {
        let is_new = self.last_trouble != github.trouble;
        self.last_trouble.clone_from(&github.trouble);
        match &github.trouble {
            _ if self.started.is_none() => Went::On,
            Some(trouble) if is_new => {
                self.started = None;
                Went::Wrong(trouble.clone())
            }
            _ if github.is_signed_in() => Went::Well,
            _ => Went::On,
        }
    }
}

impl Shell {
    pub fn sign_in_to_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let signing_in = SigningIn::new(&self.hub.read(cx).index.github);
        self.setup = Some(Setup::new(Step::GitHub(signing_in), "", window, cx));
        let asked = link.begin_github();
        self.ask_either(asked, window, cx, |shell, begun, _, cx| match begun {
            Ok(begun) => {
                if let Some(Setup {
                    step: Step::GitHub(signing_in),
                    ..
                }) = &mut shell.setup
                {
                    cx.open_url(&begun.page);
                    signing_in.started = Some(begun);
                }
            }
            Err(error) => shell.setup_failed(error, cx),
        });
        cx.notify();
    }

    pub(super) fn render_github(
        &self,
        signing_in: &SigningIn,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let has_failed = self.setup.as_ref().is_some_and(|it| it.trouble.is_some());
        let content = match &signing_in.started {
            None if has_failed => {
                let again = self.next_button("Try again", true, cx);
                vec![self.foot(None, vec![again], cx)]
            }
            None => vec![
                busy("Getting a code from GitHub", cx),
                self.foot(None, vec![], cx),
            ],
            Some(GitHubStarted { page, code, .. }) => {
                let page = page.clone();
                let open = ui::button("open-page", "Open the page again", Weight::Quiet, cx)
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page)))
                    .into_any_element();
                let words = "Enter this code on the page that just opened in your browser. Only ever \
                             enter a code you asked for yourself.";
                vec![
                    text(words, cx).into_any_element(),
                    self.command_box(code.clone(), cx),
                    busy("Waiting for you to finish there", cx),
                    self.foot(Some(open), vec![], cx),
                ]
            }
        };
        ("Sign in to GitHub".to_owned(), content)
    }
}

#[cfg(test)]
mod tests {
    use super::{GitHub, GitHubStarted, SigningIn, Went};

    #[test]
    fn an_earlier_attempts_trouble_isnt_this_ones() {
        let went_wrong = GitHub {
            trouble: Some("you said no to GitHub's question".into()),
            ..GitHub::default()
        };
        let mut signing_in = SigningIn::new(&went_wrong);
        signing_in.started = Some(GitHubStarted {
            page: "https://github.com/login/device".into(),
            code: "5C4E-1234".into(),
            ends_ms: 1,
        });
        assert_eq!(signing_in.github_changed(&went_wrong), Went::On);
        assert_eq!(signing_in.github_changed(&GitHub::default()), Went::On);
        let who = Some("dana".to_owned());
        let signed_in = GitHub {
            who,
            ..GitHub::default()
        };
        assert_eq!(signing_in.github_changed(&signed_in), Went::Well);
        let trouble = went_wrong.trouble.clone().unwrap();
        assert_eq!(signing_in.github_changed(&went_wrong), Went::Wrong(trouble));
        assert_eq!(signing_in.github_changed(&signed_in), Went::On);
    }
}
