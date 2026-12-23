use super::surface::{Clicked, Seen};
use crate::{
    names,
    over::then,
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::drafts::Of;
use meh_proto::{
    id::ThreadId,
    ui::{Asks, Button, Does},
};
use serde_json::{Value, json};
use std::rc::Rc;

pub(super) struct Typed {
    label: String,
    initial: String,
    button: String,
    is_main: bool,
    is_sent_from_inside: bool,
    confirm: Option<String>,
    sends: Sends,
}

enum Sends {
    ItsText(Value),
    TextAnd(Value),
}

impl Sends {
    fn takes(&self, typed: &str) -> Result<Value, String> {
        let text = typed.trim();
        match self {
            Self::ItsText(action) => {
                if text.is_empty() {
                    return Err(String::new());
                }
                let mut action = action.clone();
                action["text"] = json!(text);
                Ok(action)
            }
            Self::TextAnd(action) => {
                let most = Asks::LONGEST;
                let text = Asks::takes(typed).ok_or(format!("has 1 to {most} characters"))?;
                let mut about = json!({"text": text});
                if let Some(its) = action.get("about") {
                    about["about"] = its.clone();
                }
                Ok(json!({"does": action["does"], "about": about}))
            }
        }
    }

    fn action(&self) -> &Value {
        let (Self::ItsText(action) | Self::TextAnd(action)) = self;
        action
    }
}

impl Typed {
    pub(super) fn comment(placeholder: &str, button: &str, action: &Value) -> Self {
        Self {
            label: placeholder.to_owned(),
            initial: String::new(),
            button: button.to_owned(),
            is_main: false,
            is_sent_from_inside: false,
            confirm: None,
            sends: Sends::ItsText(action.clone()),
        }
    }

    pub(super) fn sent_from_inside(label: &str, action: &Value) -> Self {
        Self {
            is_sent_from_inside: true,
            ..Self::comment(label, "Comment", action)
        }
    }

    pub(super) fn asked_by(button: &Button) -> Option<Self> {
        let (Some(Asks { label, initial }), Does::Action(action)) = (&button.ask, &button.does)
        else {
            return None;
        };
        Some(Self {
            label: label.clone(),
            initial: initial.clone(),
            button: button.label.clone(),
            is_main: button.primary,
            is_sent_from_inside: false,
            confirm: button.confirm.clone(),
            sends: Sends::TextAnd(action.clone()),
        })
    }

    fn draft_in(&self, thread: Option<ThreadId>, panel: Option<String>) -> Option<Of> {
        let (Sends::ItsText(action), Some(panel)) = (&self.sends, panel) else {
            return None;
        };
        Some(Of::Field {
            thread: thread?,
            on: format!("{panel} {} {action}", self.label),
        })
    }

    fn key(&self, place: &str, seen: Option<&Seen>) -> String {
        let action = self.sends.action();
        let Self { label, initial, .. } = self;
        format!("{place}{:?}", (label, initial, action, seen))
    }
}

impl Shell {
    pub(super) fn render_typed(
        &mut self,
        typed: Typed,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let typed = Rc::new(typed);
        let clicked = self.view_now();
        let place = format!("typed-{key}/");
        let its = typed.key(&place, clicked.as_ref());
        let draft = self.draft_of_typed(&typed);
        let field = match self.inputs_in_view().get(&its) {
            Some(field) => field.clone(),
            None => {
                let (label, initial) = (typed.label.clone(), typed.initial.clone());
                let state = |window: &mut Window, cx: &mut Context<InputState>| {
                    InputState::new(window, cx)
                        .placeholder(label)
                        .default_value(initial)
                };
                let field = cx.new(|cx| state(window, cx));
                let (its, typed, clicked) = (its.clone(), typed.clone(), clicked.clone());
                let drawn = draft.clone();
                cx.subscribe_in(&field, window, move |shell, field, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        shell.send_typed(&its, &typed, &clicked, window, cx);
                    }
                    if let Some(draft) = drawn
                        .as_ref()
                        .filter(|_| matches!(event, InputEvent::Change))
                    {
                        shell.hub_types(draft, field, cx);
                    }
                })
                .detach();
                field
            }
        };
        if let Some(draft) = &draft {
            self.shows_draft(draft, &field, window, cx);
        }
        let fields = self.inputs_in_view();
        fields.retain(|key, _| !key.starts_with(&place));
        fields.insert(its.clone(), field.clone());
        let weight = match typed.is_main {
            true => Weight::Main,
            false => Weight::Plain,
        };
        let id = SharedString::from(format!("send-{key}"));
        let input = ui::input(&field).aria_label(typed.label.clone());
        let (label, is_inside) = (typed.label.clone(), typed.is_sent_from_inside);
        let send = match is_inside {
            true => ui::icon_button(id, "arrow-up", typed.button.clone(), &self.holes, cx),
            false => ui::button(id, typed.button.clone(), weight, cx),
        };
        let send = send
            .when(self.waits_in_view(cx), |button| button.opacity(0.6))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.send_typed(&its, &typed, &clicked, window, cx);
            }));
        if is_inside {
            return names::field(label, input.ends_with(send));
        }
        let input = names::field(label, input);
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(input))
            .child(send)
    }

    fn draft_of_typed(&self, typed: &Typed) -> Option<Of> {
        let is_a_panel = matches!(self.at, At::Thread(_));
        let thread = self.side.thread.filter(|_| is_a_panel);
        typed.draft_in(thread, self.side.tool())
    }

    fn hub_types(&self, of: &Of, field: &Entity<InputState>, cx: &mut Context<Self>) {
        let field = field.read(cx);
        if !field.is_composing() {
            let text = field.value();
            self.hub.update(cx, |hub, cx| hub.types(of, &text, cx));
        }
    }

    fn shows_draft(
        &self,
        of: &Of,
        field: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.hub.read(cx).drafts().text(of).to_owned();
        field.update(cx, |field, cx| {
            if !field.is_composing() && *field.value() != *text {
                field.set_value(text, window, cx);
            }
        });
    }

    fn send_typed(
        &mut self,
        its: &str,
        typed: &Typed,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.inputs_in_view().get(its).cloned();
        let Some(field) = field.filter(|_| !self.waits_in_view(cx)) else {
            return;
        };
        let text = field.read(cx).value();
        let draft = self.draft_of_typed(typed);
        let drafts = self.hub.read(cx).drafts();
        let said = draft.as_ref().and_then(|of| drafts.says(of, &text));
        let action = match typed.sends.takes(&text) {
            Ok(action) => action,
            Err(why) if why.is_empty() => return,
            Err(why) => return self.cant(format!("{} {why}.", typed.label), cx),
        };
        let (initial, clicked) = (typed.initial.clone(), clicked.clone());
        let sends = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if draft.is_none() && !shell.at.draws_in_an_account() {
                field.update(cx, |field, cx| {
                    field.set_value(initial.clone(), window, cx);
                });
            }
            shell.acts(action.clone(), said.clone(), &clicked, window, cx);
        };
        self.once_sure(typed.confirm.as_deref(), &typed.button, sends, window, cx);
    }

    pub(super) fn acts_once_sure(
        &mut self,
        action: Value,
        confirm: Option<&str>,
        button: &str,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clicked = clicked.clone();
        let acts = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            shell.acts(action.clone(), None, &clicked, window, cx);
        };
        self.once_sure(confirm, button, acts, window, cx);
    }

    fn once_sure(
        &mut self,
        confirm: Option<&str>,
        button: &str,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match confirm {
            Some(question) => {
                self.confirm(question.to_owned(), "", button, then(run), window, cx);
            }
            None => run(self, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn asks(about: Option<Value>) -> Typed {
        let mut button = Button::new("Create", json!({"does": "create"}));
        if let Some(about) = about {
            button.does = Does::Action(json!({"does": "create", "about": about}));
        }
        button.ask = Some(Asks {
            label: "Name".to_owned(),
            initial: "threads".to_owned(),
        });
        Typed::asked_by(&button).unwrap()
    }

    #[test]
    fn what_was_typed_goes_with_what_its_about() {
        let its = asks(Some(json!("team a")));
        let sent = json!({"does": "create", "about": {"text": "mine", "about": "team a"}});
        assert_eq!(its.sends.takes(" mine "), Ok(sent));
        let sent = json!({"does": "create", "about": {"text": "mine"}});
        assert_eq!(asks(None).sends.takes("mine"), Ok(sent));
        let long = "é".repeat(Asks::LONGEST);
        assert!(its.sends.takes(&long).is_ok());
        for typed in ["", "  ", &format!("{long}é")] {
            assert!(its.sends.takes(typed).unwrap_err().contains("1 to 80"));
        }
        let comment = Typed::comment("Comment", "Send", &json!({"type": "comment", "text": ""}));
        let sent = json!({"type": "comment", "text": "hi"});
        assert_eq!(comment.sends.takes("hi"), Ok(sent));
        assert_eq!(comment.sends.takes(" "), Err(String::new()));
    }

    #[test]
    fn a_name_for_one_team_isnt_in_the_field_of_another() {
        let key = |about: &str| asks(Some(json!(about))).key("typed-1/", None);
        assert_eq!(key("a"), key("a"));
        assert_ne!(key("a"), key("b"));
    }

    #[test]
    fn a_field_of_another_step_or_account_isnt_the_same_one() {
        let seen = |from: &str, at: i32| Seen {
            from: from.to_owned(),
            at: Some(json!(at)),
        };
        let key = |seen: Seen| asks(None).key("typed-1/", Some(&seen));
        assert_eq!(key(seen("a", 1)), key(seen("a", 1)));
        assert_ne!(key(seen("a", 1)), key(seen("a", 2)));
        assert_ne!(key(seen("a", 1)), key(seen("b", 1)));
    }
}
