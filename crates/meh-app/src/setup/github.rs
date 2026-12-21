use super::{Setup, Step};
use crate::{
    shell::Shell,
    ui::{self, Hangs as _, Weight, busy, field, text},
};
use gpui_kit::*;
use meh_desktop::browser::Door;
use meh_link::client::ClientError;

pub enum SigningIn {
    Browser {
        page: Option<String>,
        _waiting: Task<()>,
    },
    Checking,
    Failed,
}

impl Shell {
    pub fn sign_in_to_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let waiting = cx.spawn_in(window, async move |shell, cx| {
            let say = |error: ClientError| error.to_string();
            let lost = |error: std::io::Error| format!("couldn't wait for your browser: {error}");
            let work = async {
                let door = link.run(async { Ok(Door::open().await) }).await;
                let door = door.map_err(say)?.map_err(lost)?;
                let begun = link.begin_github(door.redirect()).await;
                let url = begun.map_err(say)?.url;
                let _ = shell.update(cx, |shell, cx| {
                    cx.open_url(&url);
                    if let Some(SigningIn::Browser { page, .. }) = shell.signing_in_to_github() {
                        *page = Some(url);
                    }
                    cx.notify();
                });
                let back = link.run(async { Ok(door.wait().await) }).await;
                back.map_err(say)?.map_err(lost)
            };
            let back = work.await;
            let _ = shell.update_in(cx, |shell, window, cx| match back {
                Ok(back) => shell.back_from_github(back, window, cx),
                Err(error) => shell.github_failed(error, cx),
            });
        });
        let signing_in = SigningIn::Browser {
            page: None,
            _waiting: waiting,
        };
        let step = Step::GitHub(signing_in);
        let before = self.setup.take().and_then(|setup| match setup.step {
            Step::Project { .. } => Some(Box::new(setup)),
            _ => setup.before,
        });
        self.setup = Some(Setup {
            before,
            ..Setup::new(step, "http://127.0.0.1:…", window, cx)
        });
        cx.notify();
    }

    fn signing_in_to_github(&mut self) -> Option<&mut SigningIn> {
        match &mut self.setup.as_mut()?.step {
            Step::GitHub(signing_in) => Some(signing_in),
            _ => None,
        }
    }

    pub(super) fn back_from_github(
        &mut self,
        back: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let Some(signing_in) = self.signing_in_to_github() else {
            return;
        };
        *signing_in = SigningIn::Checking;
        let asked = link.finish_github(back);
        self.ask_either(asked, window, cx, |shell, finished, window, cx| {
            if shell.signing_in_to_github().is_none() {
                return;
            }
            match finished {
                Ok(()) => shell.close_setup(window, cx),
                Err(error) => shell.github_failed(error, cx),
            }
        });
        cx.notify();
    }

    fn github_failed(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(signing_in) = self.signing_in_to_github() {
            *signing_in = SigningIn::Failed;
            self.setup_failed(error, cx);
        }
    }

    pub(super) fn render_github(
        &self,
        signing_in: &SigningIn,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let setup = self.setup.as_ref();
        let content = match signing_in {
            SigningIn::Failed => {
                let again = self.next_button("Try again", true, cx);
                vec![self.foot(None, vec![again], cx)]
            }
            SigningIn::Browser { page: None, .. } => {
                vec![
                    busy("Opening your browser", cx),
                    self.foot(None, vec![], cx),
                ]
            }
            SigningIn::Browser {
                page: Some(page), ..
            } => {
                let page = page.clone();
                let open = ui::button("open-page", "Open the page again", Weight::Quiet, cx)
                    .hangs_left()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page)))
                    .into_any_element();
                let words = "Sign in on the page that just opened in your browser. meh takes it from there.";
                let mut content = vec![text(words, cx).into_any_element()];
                let mut next = vec![];
                if let Some(typed) = setup.map(|setup| &setup.field) {
                    let ready = !typed.read(cx).value().trim().is_empty();
                    next.push(self.next_button("Continue", ready, cx));
                    let label = "If the last page won't load, paste its address here";
                    content.push(field(label, typed, cx));
                }
                content.push(self.foot(Some(open), next, cx));
                content
            }
            SigningIn::Checking => {
                vec![
                    busy("Checking who's signed in", cx),
                    self.foot(None, vec![], cx),
                ]
            }
        };
        ("Sign in to GitHub".to_owned(), content)
    }
}
