use super::{LINE, line};
use crate::{
    emblem::{emblem, tile},
    look::look,
    motion,
    names::Named as _,
    over::Over,
    rows::needs_you,
    shell::Shell,
    ui::{self, Lit as _, Ring as _, Weight},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::sign_ins::{self, Logo, Row};
use meh_link::api::sign_ins::SignInTo;
use std::time::Duration;

const TALLEST: Pixels = px(320.);
const WIDTH: Pixels = px(340.);
const LOGO: Pixels = px(18.);
const LINES_LOGO: Pixels = px(16.);
const SPOT: &str = "sign-ins";
const IN_THE_BROWSER: &str = "Finish in your browser";
const TICK_FOR: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct SignedIn {
    name: Option<String>,
    _fades: Option<Task<()>>,
}

impl Shell {
    pub(crate) fn wanted_sign_ins(&self, cx: &App) -> Vec<Row> {
        match self.is_adding_a_device() {
            true => vec![],
            false => sign_ins::rows(&self.hub.read(cx).index),
        }
    }

    pub(crate) fn sign_in_wanted(
        &mut self,
        to: SignInTo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match to {
            SignInTo::Profile {
                profile,
                on: Some(device),
            } => self.sign_in_on(device, profile, window, cx),
            SignInTo::Profile { profile, on: None } => self.sign_in_to(profile, window, cx),
            SignInTo::Connector { connector } => self.sign_in_to_connector(connector, window, cx),
        }
    }

    pub(crate) fn sign_in_if_told(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(to) = self.hub.read(cx).signs_in_to else {
            return;
        };
        let is_wanted = sign_ins::rows(&self.hub.read(cx).index)
            .iter()
            .any(|row| row.to == to);
        if is_wanted && self.is_the_last_used(window, cx) {
            self.hub.update(cx, |hub, _| hub.signs_in_to = None);
            window.activate_window();
            self.over = None;
            self.sign_in_wanted(to, window, cx);
        }
    }

    pub(crate) fn has_signed_in_to(&mut self, name: String, cx: &mut Context<Self>) {
        let fades = cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(TICK_FOR).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.signed_in = SignedIn::default();
                cx.notify();
            });
        });
        self.signed_in = SignedIn {
            name: Some(name),
            _fades: Some(fades),
        };
        cx.notify();
    }

    fn is_in_the_browser(&self, to: SignInTo) -> bool {
        match to {
            SignInTo::Connector { connector } => self.fields.connectors.is_signing_in(connector),
            SignInTo::Profile { .. } => false,
        }
    }

    pub(super) fn render_sign_ins(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.wanted_sign_ins(cx);
        let line = match &rows[..] {
            [] => {
                let words = format!("Signed in to {}", self.signed_in.name.as_ref()?);
                line("signed-in", "check", words, "", false, cx).cursor_default()
            }
            [only] => self.render_only_sign_in(only, cx),
            several => self.render_several_sign_ins(several, cx),
        };
        let line = div()
            .relative()
            .flex_none()
            .px(px(8.))
            .pt(px(6.))
            .child(line);
        Some(motion::arrive(line, "sign-ins-came", motion::USUAL, cx))
    }

    fn render_only_sign_in(&self, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let to = row.to;
        let is_in_the_browser = self.is_in_the_browser(to);
        let words = match is_in_the_browser {
            true => IN_THE_BROWSER.to_owned(),
            false => row.words(),
        };
        let group = SharedString::from("only-sign-in");
        let mark = match is_in_the_browser {
            true => ui::spinner("signing-in", &look),
            false => self.render_account(row, LINES_LOGO, cx),
        };
        let away = self.render_away(row, is_in_the_browser, cx);
        let end = match is_in_the_browser {
            true => div().child(away),
            false => ends(needs_you(cx), away, &group),
        };
        div()
            .id("sign-in")
            .role(Role::Button)
            .named(words.clone())
            .tab_index(0)
            .group(group)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(LINE)
            .pl(px(7.))
            .pr(px(3.))
            .rounded(px(6.))
            .text_color(look.quiet)
            .lit(None, look.hover)
            .ring(look.focus)
            .child(mark)
            .child(div().flex_1().min_w_0().truncate().child(words))
            .child(end)
            .when(!is_in_the_browser, |line| {
                line.cursor_pointer()
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.sign_in_wanted(to, window, cx);
                    }))
            })
    }

    fn render_several_sign_ins(&self, rows: &[Row], cx: &mut Context<Self>) -> Stateful<Div> {
        let is_open = matches!(self.over, Some(Over::SignIns { .. }));
        let words = sign_ins::line(rows).unwrap_or_default();
        line("sign-ins", "log-in", words, "", is_open, cx)
            .relative()
            .child(div().flex_1())
            .child(needs_you(cx))
            .child(self.spots.record(SPOT.into()))
            .on_click(cx.listener(|shell, _, window, cx| shell.show_sign_ins(window, cx)))
    }

    fn show_sign_ins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.over, Some(Over::SignIns { .. })) {
            return self.dismiss(window, cx);
        }
        self.let_go_of_page(cx);
        self.list_focus.focus(window, cx);
        let opened = self.next_opened();
        self.over = Some(Over::SignIns { opened });
        cx.notify();
    }

    pub fn close_sign_ins_if_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_several = self.wanted_sign_ins(cx).len() > 1;
        if matches!(self.over, Some(Over::SignIns { .. })) && !has_several {
            self.dismiss(window, cx);
        }
    }

    fn render_account(&self, row: &Row, size: Pixels, cx: &App) -> AnyElement {
        match &row.logo {
            Logo::Agent(harness) => ui::agent(*harness, &look(cx)).size(size).into_any_element(),
            Logo::Extension(icon) => tile(icon, size, cx).into_any_element(),
            Logo::Site(site) => {
                let icon = self.hub.read(cx).icon(site.as_ref());
                emblem(icon, size, cx).into_any_element()
            }
        }
    }

    fn render_away(
        &self,
        row: &Row,
        is_in_the_browser: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let to = row.to;
        let words = match is_in_the_browser {
            true => "Cancel",
            false => "Not now",
        };
        let id = SharedString::from(format!("not-now-{}", row.name));
        ui::icon_button(id, "x", words, &self.holes, cx)
            .size(px(24.))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                match to {
                    SignInTo::Connector { connector } if is_in_the_browser => {
                        shell.stop_waiting_for(connector, cx);
                    }
                    _ => shell.hub.update(cx, |hub, cx| hub.put_off_sign_in(to, cx)),
                }
            }))
    }

    pub(crate) fn render_wanted_sign_in(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let to = row.to;
        let is_in_the_browser = self.is_in_the_browser(to);
        let group = SharedString::from(format!("wanted-{}", row.name));
        let away = self.render_away(row, is_in_the_browser, cx);
        let end = match is_in_the_browser {
            true => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(look.quiet)
                .child(IN_THE_BROWSER)
                .child(ui::spinner("signing-in", &look))
                .child(away),
            false => {
                let id = SharedString::from(format!("sign-in-to-{}", row.name));
                let says = row.words();
                let button = ui::button_named(id, says, "Sign in", Weight::Plain, cx);
                let button = button.on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    if !matches!(to, SignInTo::Connector { .. }) {
                        shell.over = None;
                    }
                    shell.sign_in_wanted(to, window, cx);
                }));
                let away = away.invisible().group_hover(group.clone(), Styled::visible);
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(away)
                    .child(button)
            }
        };
        div()
            .id(group.clone())
            .role(Role::Group)
            .named(row.name.clone())
            .group(group)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(40.))
            .pl(px(9.))
            .pr(px(6.))
            .rounded(px(6.))
            .hover(|style| style.bg(look.raise_2))
            .child(self.render_account(row, LOGO, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(row.name.clone()),
            )
            .child(end.flex_none())
            .into_any_element()
    }

    pub fn render_sign_ins_card(
        &self,
        opened: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = self.wanted_sign_ins(cx);
        let rows: Vec<_> = rows
            .iter()
            .map(|row| self.render_wanted_sign_in(row, cx))
            .collect();
        let rows = div()
            .id("sign-in-rows")
            .flex()
            .flex_col()
            .max_h(TALLEST.min(window.viewport_size().height * 0.7))
            .overflow_y_scroll()
            .children(rows);
        let card = ui::popup(cx)
            .id("sign-ins-card")
            .key_context("List")
            .track_focus(&self.list_focus)
            .role(Role::Dialog)
            .named("Sign in")
            .w(WIDTH)
            .child(rows)
            .on_mouse_down_out(cx.listener(|shell, event: &MouseDownEvent, window, cx| {
                if !shell.spots.is_on(SPOT, event.position) {
                    shell.dismiss(window, cx);
                }
            }));
        let card = ui::float(card, ("sign-ins-card", opened), &self.holes, cx);
        anchored()
            .anchor(Anchor::BottomLeft)
            .position(self.spots.over_first(&[SPOT]))
            .snap_to_window_with_margin(px(8.))
            .child(card)
            .into_any_element()
    }
}

fn ends(dot: Div, away: Stateful<Div>, group: &SharedString) -> Div {
    let dot = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_end()
        .pr(px(4.))
        .child(dot)
        .group_hover(group.clone(), Styled::invisible);
    div()
        .relative()
        .flex_none()
        .child(dot)
        .child(away.invisible().group_hover(group.clone(), Styled::visible))
}
