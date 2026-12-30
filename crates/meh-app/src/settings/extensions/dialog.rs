use super::runs_on::IN_A_DIALOG;
use crate::{
    SubmitDialog,
    overlays::{centred, dialog_body, dialog_trouble, tallest_dialog},
    question::DrawnQuestion,
    setup::{TO_ADD_A_PROFILE, top_of_a_setup},
    shell::{At, Shell},
    theme::look,
    ui::{self, Weight, sentence},
    ui_inspector::{self, Named as _},
};
use gpui_kit::{component::FocusTrapElement as _, prelude::FluentBuilder as _, *};
use meh_client::{connectors, query::Fresh};
use meh_link::{
    api::{
        extensions::{
            SetUpExtension, SetupBegun,
            view_model::{Adds, Another, ExtensionPageView, OnceAdded},
        },
        permissions::Question,
        todos::What,
    },
    shared::ToolOwner,
};
use meh_proto::{extension::ExtensionId, id::ThreadId};
use std::sync::Arc;

const WIDTH: Pixels = px(480.);
const HEIGHT: Pixels = px(396.);
const TOP: Pixels = px(160.);
const AROUND: Pixels = px(16.);
const TALL_ROW: Pixels = px(58.);

pub struct Dialog {
    opened: usize,
    id: ExtensionId,
    step: Step,
    trouble: Option<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

enum Step {
    Add {
        asks: Box<Question>,
        adds: Box<Adds>,
        is_adding: bool,
    },
    SetUp {
        is_starting: bool,
    },
}

impl Dialog {
    fn shows(&mut self, step: Step) {
        self.step = step;
        self.trouble = None;
        self.scroll = ScrollHandle::new();
    }

    fn adds_an_agent(&self) -> bool {
        matches!(&self.step, Step::Add { asks, .. } if asks.adds_an_agent)
    }

    fn sets_up(&mut self) -> Option<&mut bool> {
        match &mut self.step {
            Step::SetUp { is_starting } => Some(is_starting),
            Step::Add { .. } => None,
        }
    }

    fn adds(&mut self, extension: &str) -> Option<&mut Self> {
        let is_adding = matches!(
            self.step,
            Step::Add {
                is_adding: true,
                ..
            }
        );
        (is_adding && self.id.as_str() == extension).then_some(self)
    }
}

enum Foot {
    Add { is_adding: bool },
    SetUp { is_starting: bool },
    Later,
    Done,
}

fn two_lines(
    lead: AnyElement,
    name: impl Into<SharedString>,
    about: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let about = about.into();
    let words = div()
        .flex_1()
        .min_w_0()
        .child(div().font_weight(FontWeight::MEDIUM).child(name.into()))
        .children((!about.is_empty()).then(|| ui::quiet(about, cx)));
    let lead = div()
        .flex()
        .flex_none()
        .w(px(20.))
        .justify_center()
        .child(lead);
    div()
        .w_full()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(16.))
        .min_h(TALL_ROW)
        .py(px(6.))
        .child(lead)
        .child(words)
}

fn quiet_icon(name: &str, cx: &App) -> AnyElement {
    let icon = ui::icon(name).text_color(look(cx).quiet);
    icon.into_any_element()
}

impl Shell {
    fn open_extension_dialog(
        &mut self,
        id: ExtensionId,
        step: Step,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.artifact_extension = None;
        self.let_go_of_page(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.fields.extensions.dialog = Some(Dialog {
            opened: self.next_opened(),
            id,
            step,
            trouble: None,
            focus,
            scroll: ScrollHandle::new(),
        });
        self.follow_whats_shown(cx);
        self.follow_extension_dialog(window, cx);
        cx.notify();
    }

    pub(super) fn ask_to_add(
        &mut self,
        id: ExtensionId,
        asks: Question,
        adds: Adds,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step = Step::Add {
            asks: Box::new(asks),
            adds: Box::new(adds),
            is_adding: false,
        };
        self.open_extension_dialog(id, step, window, cx);
    }

    pub fn set_up_extension(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_starting = false;
        self.open_extension_dialog(id, Step::SetUp { is_starting }, window, cx);
    }

    pub fn close_extension_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.fields.extensions.dialog.take().is_some();
        if was_open {
            self.focus_main(window, cx);
            cx.notify();
        }
        was_open
    }

    pub fn has_extension_dialog(&self) -> bool {
        self.fields.extensions.dialog.is_some()
    }

    pub fn extension_dialog_focus(&self) -> Option<FocusHandle> {
        self.fields
            .extensions
            .dialog
            .as_ref()
            .map(|it| it.focus.clone())
    }

    pub fn focus_extension_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let dialog = self.fields.extensions.dialog.as_ref();
        dialog.inspect(|it| it.focus.focus(window, cx)).is_some()
    }

    fn leaves_for_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = self.fields.extensions.dialog.as_ref();
        let extension = dialog.map(|dialog| dialog.id);
        self.close_extension_dialog(window, cx);
        let works = |id: &ExtensionId| self.known_page(*id).is_some_and(|its| its.works);
        if let Some(extension) = extension.filter(|id| !works(id)) {
            let whats = vec![What::Extension { extension }];
            self.hub.update(cx, |hub, cx| hub.put_off(whats, cx));
        }
    }

    pub(super) fn couldnt_add_in_dialog(
        &mut self,
        extension: &str,
        why: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let dialog = self.fields.extensions.dialog.as_mut();
        let Some(dialog) = dialog.and_then(|it| it.adds(extension)) else {
            return false;
        };
        if let Step::Add { is_adding, .. } = &mut dialog.step {
            *is_adding = false;
        }
        dialog.trouble = Some(sentence(why));
        cx.notify();
        true
    }

    pub(super) fn asks_again_in_dialog(
        &mut self,
        extension: &str,
        another: &Another,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(asks), [adds]) = (&another.now.asks, another.now.does.adds()) else {
            return false;
        };
        let dialog = self.fields.extensions.dialog.as_mut();
        if let Some(dialog) = dialog.and_then(|it| it.adds(extension)) {
            dialog.shows(Step::Add {
                asks: Box::new(asks.clone()),
                adds: Box::new(adds.clone()),
                is_adding: true,
            });
        }
        self.couldnt_add_in_dialog(extension, &another.why, cx)
    }

    pub(in crate::settings) fn page_of_the_dialog(&self, cx: &App) -> Option<ExtensionId> {
        let dialog = self.fields.extensions.dialog.as_ref();
        let id = dialog.map(|dialog| dialog.id);
        let id = id.or(self.agent_being_set_up());
        id.filter(|id| self.is_there(At::ExtensionSettings(*id), cx))
    }

    fn known_page(&self, id: ExtensionId) -> Option<Arc<ExtensionPageView>> {
        self.page_of_extension(id).here().cloned()
    }

    pub fn follow_extension_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.fields.extensions.dialog else {
            return self.follow_agent_being_set_up(window, cx);
        };
        let id = dialog.id;
        let is_an_agent = dialog.adds_an_agent();
        let is_there = self.is_there(At::ExtensionSettings(id), cx);
        let page = self.follows_page_of(id);
        let once_added = match (page.is(), page.here()) {
            (Fresh::Now, Some(page)) => page.once_added,
            (Fresh::Failed(_), _) if !is_an_agent => OnceAdded::Done,
            _ => OnceAdded::Waits,
        };
        let has_its_agent =
            page.is() == Fresh::Now && page.here().is_some_and(|page| page.agent.is_some());
        let Some(dialog) = &mut self.fields.extensions.dialog else {
            return;
        };
        match dialog.step {
            Step::Add {
                is_adding: false, ..
            } => {}
            Step::Add { .. } if !is_there => {}
            Step::Add { .. } if is_an_agent && has_its_agent => {
                self.fields.extensions.dialog = None;
                self.set_up_agent(id, true, window, cx);
            }
            Step::Add { .. } => match once_added {
                OnceAdded::SetsUp => dialog.shows(Step::SetUp { is_starting: false }),
                OnceAdded::Waits => {}
                OnceAdded::Done => drop(self.close_extension_dialog(window, cx)),
            },
            _ if !is_there => drop(self.close_extension_dialog(window, cx)),
            Step::SetUp { .. } => {}
        }
    }

    fn adds_it(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.fields.extensions.dialog else {
            return;
        };
        let Step::Add {
            adds, is_adding, ..
        } = &mut dialog.step
        else {
            return;
        };
        if std::mem::replace(is_adding, true) {
            return;
        }
        let adds = (**adds).clone();
        dialog.trouble = None;
        self.takes(vec![adds], window, cx);
    }

    fn sets_it_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.fields.extensions.dialog else {
            return;
        };
        let (extension, opened) = (dialog.id, dialog.opened);
        let is_new = dialog
            .sets_up()
            .is_some_and(|it| !std::mem::replace(it, true));
        if !is_new {
            return;
        }
        dialog.trouble = None;
        cx.notify();
        let thread = ThreadId::made_at(meh_client::now_ms());
        let sets_up = SetUpExtension { extension, thread };
        self.does_then(sets_up, window, cx, move |shell, begun, window, cx| {
            let dialog = shell.fields.extensions.dialog.as_mut();
            let Some(dialog) = dialog.filter(|it| it.opened == opened) else {
                return begun.map_or(Ok(()), |begun| begun.map(drop));
            };
            if let Some(is_starting) = dialog.sets_up() {
                *is_starting = false;
            }
            let Some(begun) = begun else {
                return Ok(());
            };
            match begun.as_deref() {
                Ok(SetupBegun::Ready) => {}
                Ok(&SetupBegun::Started { thread }) => {
                    shell.close_extension_dialog(window, cx);
                    shell.setup = None;
                    shell.go(At::Thread(thread), window, cx);
                }
                Ok(&SetupBegun::SignsIn { device, profile }) => {
                    shell.close_extension_dialog(window, cx);
                    shell.sign_in_on(device, profile, window, cx);
                }
                Ok(&SetupBegun::NoProfile { device }) => {
                    shell.close_extension_dialog(window, cx);
                    shell.add_profile_on(device, window, cx);
                }
                Err(why) => dialog.trouble = Some(sentence(&why.words())),
            }
            Ok(())
        });
    }

    fn submit_extension_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let foot = self
            .fields
            .extensions
            .dialog
            .as_ref()
            .map(|dialog| self.foot_of(dialog));
        match foot {
            Some(Foot::Add { .. }) => self.adds_it(window, cx),
            Some(Foot::SetUp { .. }) => self.sets_it_up(window, cx),
            Some(Foot::Done) => drop(self.close_extension_dialog(window, cx)),
            Some(Foot::Later) | None => {}
        }
    }

    fn foot_of(&self, dialog: &Dialog) -> Foot {
        let page = self.known_page(dialog.id);
        let is_starting = match dialog.step {
            Step::Add { is_adding, .. } => return Foot::Add { is_adding },
            Step::SetUp { is_starting } => is_starting,
        };
        let its = page.as_ref().and_then(|page| page.runs_on.as_ref());
        if is_starting || its.is_some_and(|its| its.could_set_up()) {
            return Foot::SetUp { is_starting };
        }
        match page.is_some_and(|page| page.works) {
            true => Foot::Done,
            false => Foot::Later,
        }
    }

    pub fn render_extension_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.fields.extensions.dialog.as_ref()?;
        let title = match &dialog.step {
            Step::Add { asks, .. } => asks.title.clone(),
            Step::SetUp { .. } => {
                let state = &self.hub.read(cx).index.state;
                let name = state.extension_name(dialog.id.as_str());
                format!("Set up {name}")
            }
        };
        let (heading, body, agrees): (_, Vec<_>, _) = match &dialog.step {
            Step::Add { asks, .. } => {
                let DrawnQuestion {
                    heading,
                    text,
                    provenance,
                    caution,
                    details,
                    button,
                    badge: _,
                } = DrawnQuestion::of(asks, None, window, cx);
                let text = text.map(|text| text.pb(px(10.)).into_any_element());
                let provenance = provenance.map(IntoElement::into_any_element);
                let caution = caution.map(IntoElement::into_any_element);
                (
                    heading,
                    text.into_iter()
                        .chain(provenance)
                        .chain(caution)
                        .chain(details)
                        .collect(),
                    button,
                )
            }
            Step::SetUp { .. } => {
                let its = DrawnQuestion::plain(&title, "", "", window, cx);
                let name = its.text.map(IntoElement::into_any_element);
                let body = name.into_iter().chain(self.render_set_up(dialog.id, cx));
                (its.heading, body.collect(), its.button)
            }
        };
        let foot = self.foot_of(dialog);
        let is_adding = matches!(foot, Foot::Add { is_adding: true });
        let cancel = matches!(foot, Foot::Add { .. }).then(|| {
            let words = if is_adding { "Close" } else { "Cancel" };
            ui::button("leave", words, Weight::Plain, cx).on_click(cx.listener(
                |shell, _, window, cx| {
                    shell.close_extension_dialog(window, cx);
                },
            ))
        });
        let later = matches!(foot, Foot::SetUp { .. } | Foot::Later).then(|| {
            ui::button("leave", "Later", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.leaves_for_later(window, cx)))
        });
        let begins = |id: &'static str, words: String, is_at_it: bool, cx: &App| {
            ui::button(id, words, Weight::Main, cx)
                .when(is_at_it, |button| button.opacity(0.5))
                .children(ui_inspector::off(is_at_it))
                .children(ui::working(is_at_it, Weight::Main, cx))
        };
        let last = match foot {
            Foot::Add { is_adding } => Some(
                begins("agree", agrees, is_adding, cx)
                    .on_click(cx.listener(|shell, _, window, cx| shell.adds_it(window, cx))),
            ),
            Foot::SetUp { is_starting } => Some(
                begins("set-up", "Set up".to_owned(), is_starting, cx)
                    .on_click(cx.listener(|shell, _, window, cx| shell.sets_it_up(window, cx))),
            ),
            Foot::Later => None,
            Foot::Done => Some(ui::button("leave", "Done", Weight::Main, cx).on_click(
                cx.listener(|shell, _, window, cx| {
                    shell.close_extension_dialog(window, cx);
                }),
            )),
        };
        let size = window.viewport_size();
        let is_an_agent = dialog.adds_an_agent();
        let (width, height, top, inset) = match is_an_agent {
            true => {
                let top = top_of_a_setup(size);
                let height = TO_ADD_A_PROFILE.height.min(size.height - top - px(24.));
                let width = TO_ADD_A_PROFILE.width.min(size.width - px(40.));
                (width, height, top, px(20.))
            }
            false => {
                let height = HEIGHT.min(size.height - AROUND * 2.);
                let top = TOP.min((size.height - height) / 2.);
                (WIDTH.min(size.width - AROUND * 2.), height, top, px(18.))
            }
        };
        let most = tallest_dialog(top, size.height).max(height);
        let box_ = ui::popup(cx)
            .focus_trap("extension-dialog", &dialog.focus)
            .key_context("Dialog")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .on_action(cx.listener(|shell, _: &SubmitDialog, window, cx| {
                shell.submit_extension_dialog(window, cx);
            }))
            .w(width)
            .min_h(height)
            .max_h(most)
            .p(inset)
            .gap(px(6.))
            .child(heading.gap(px(6.)).min_h(px(28.)))
            .child(dialog_body("dialog-body", body, &dialog.scroll, cx))
            .children(
                dialog
                    .trouble
                    .as_ref()
                    .or(self.fields.extensions.trouble.as_ref())
                    .map(|why| dialog_trouble(why, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(6.))
                    .children(cancel)
                    .children(later)
                    .children(last),
            )
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                let enter = event.keystroke.key == "enter" && !event.keystroke.modifiers.modified();
                let dialog = shell.fields.extensions.dialog.as_ref();
                if !enter || !dialog.is_some_and(|it| it.focus.is_focused(window)) {
                    return;
                }
                cx.stop_propagation();
                shell.submit_extension_dialog(window, cx);
            }))
            .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                if shell.over.is_none() {
                    shell.close_extension_dialog(window, cx);
                }
            }));
        let box_ = ui::float(box_, ("extension-dialog", dialog.opened), &self.holes, cx);
        let element = ui::shade(cx).child(centred(top, box_));
        Some(deferred(element).with_priority(5).into_any_element())
    }

    fn render_set_up(&self, id: ExtensionId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let line = |name: &'static str, select: Stateful<Div>| {
            let line = div().flex().flex_none().min_h(px(36.)).gap(px(14.));
            let line = line.items_center().justify_between();
            let name = div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .child(name);
            line.child(name).child(select).into_any_element()
        };
        let mut all: Vec<_> = self.sign_in_line(id, cx).into_iter().collect();
        let page = self.known_page(id);
        if let Some(its) = page.as_ref().and_then(|page| page.runs_on.as_ref()) {
            let select = self.select_where(id, its, "set-up-runs-on", cx);
            all.push(line("Runs on", select));
            let rows = self.rows_that_wait(its, IN_A_DIALOG, cx).into_iter();
            all.extend(rows.map(IntoElement::into_any_element));
        }
        let used_in = self.select_where_its_used("set-up-used-in", id.into(), cx);
        all.extend(used_in.map(|select| line("Used in", select)));
        all
    }

    fn sign_in_line(&self, id: ExtensionId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let host = index.state.about(id.as_str())?.account.as_ref()?.at.clone();
        let whose = ToolOwner::from(id);
        let its = connectors::row_of(index, whose)?;
        if let Some(words) = self.how_far_it_is(whose, cx) {
            let ring = ui::spinner(&look(cx));
            let cancel = ui::button("cancel-sign-in", "Cancel", Weight::Plain, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.stop_waiting_for(whose, cx)));
            let line = two_lines(ring, words, "", cx).child(cancel);
            return Some(line.into_any_element());
        }
        let line = match its.wants_sign_in {
            None => {
                let words = format!("Signed in to {host}");
                two_lines(quiet_icon("check", cx), words, "", cx)
            }
            Some(_) => {
                let words = format!("Sign in to {host}");
                let sign_in = ui::button("sign-in", "Sign in", Weight::Main, cx)
                    .named(words.clone())
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.sign_in_to_connector(whose, window, cx);
                    }));
                let lead = quiet_icon("log-in", cx);
                two_lines(lead, words, "Opens your browser", cx).child(sign_in)
            }
        };
        Some(line.into_any_element())
    }
}
