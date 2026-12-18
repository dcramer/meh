use crate::{
    names::Named as _,
    over::then,
    rows::{Row, needs_you},
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::connectors;

impl Shell {
    pub(super) fn github_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let index = &self.hub.read(cx).index;
        let github = &index.github;
        let row = Row::new("GitHub").detail(match (github.cannot_sign_in, github.is_over) {
            (true, _) => "This build of meh can't sign in",
            (false, true) => "Its sign-in ran out",
            (false, false) => "To follow, open and merge pull requests",
        });
        let row = match connectors::needs_github(index) {
            true => row.lead(needs_you(cx)),
            false => row.icon("github", cx),
        };
        let row = match github.who.clone().filter(|_| github.is_signed_in()) {
            Some(who) => {
                let leave = ui::button("github", "Sign out", Weight::Plain, cx).on_click(
                    cx.listener(|shell, _, window, cx| shell.confirm_leaving_github(window, cx)),
                );
                row.state(who, cx)
                    .control(leave.named("Sign out of GitHub"))
            }
            None if github.cannot_sign_in => row,
            None => {
                let sign_in = ui::button("github", "Sign in", Weight::Plain, cx).on_click(
                    cx.listener(|shell, _, window, cx| shell.sign_in_to_github(window, cx)),
                );
                row.control(sign_in.named("Sign in to GitHub"))
            }
        };
        row.render(cx)
    }

    fn confirm_leaving_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let what = "meh stops following pull requests, and agents can't open them. Any other \
                    gateway you signed in on is signed out too.";
        let leave = then(|shell, _, cx| {
            if let Some(link) = shell.link(cx) {
                let asked = link.leave_github();
                shell.hub.update(cx, |hub, cx| {
                    hub.report(asked, "Couldn't sign out of GitHub", cx)
                });
            }
        });
        self.confirm("Sign out of GitHub?", what, "Sign out", leave, window, cx);
    }
}
