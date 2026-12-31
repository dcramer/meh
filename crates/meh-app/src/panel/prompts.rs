use super::host::{Clicked, Seen, TypedSubscription, ViewHost};
use crate::{
    overlays::then,
    shell::Shell,
    ui::{self, Weight},
    ui_inspector,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{component::input::InputState, *};
use meh_client::drafts::Of;
use meh_proto::{
    id::ThreadId,
    ui::{Asks, Button, Does},
};
use serde_json::{Value, json};
use std::rc::Rc;

pub(crate) struct Typed {
    pub(crate) label: String,
    pub(crate) initial: String,
    pub(crate) button: String,
    is_main: bool,
    pub(crate) danger: bool,
    is_sent_from_inside: bool,
    pub(crate) confirm: Option<String>,
    pub(crate) sends: Sends,
}

pub(crate) enum Sends {
    ItsText(Value),
    TextAnd(Value),
}

impl Sends {
    pub(crate) fn takes(&self, typed: &str) -> Result<Value, String> {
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
                Ok(Asks::says(action, text))
            }
        }
    }

    fn action(&self) -> &Value {
        let (Self::ItsText(action) | Self::TextAnd(action)) = self;
        action
    }
}

impl Typed {
    pub(crate) fn comment(placeholder: &str, button: &str, action: &Value) -> Self {
        Self {
            label: placeholder.to_owned(),
            initial: String::new(),
            button: button.to_owned(),
            is_main: false,
            danger: false,
            is_sent_from_inside: false,
            confirm: None,
            sends: Sends::ItsText(action.clone()),
        }
    }

    pub(crate) fn sent_from_inside(label: &str, action: &Value) -> Self {
        Self {
            is_sent_from_inside: true,
            ..Self::comment(label, "Comment", action)
        }
    }

    pub(crate) fn asked_by(button: &Button) -> Option<Self> {
        let (Some(Asks { label, initial }), Does::Action(action)) = (&button.ask, &button.does)
        else {
            return None;
        };
        Some(Self {
            label: label.clone(),
            initial: initial.clone(),
            button: button.label.clone(),
            is_main: button.primary,
            danger: button.danger,
            is_sent_from_inside: false,
            confirm: button.confirm.clone(),
            sends: Sends::TextAnd(action.clone()),
        })
    }

    pub(crate) fn draft_in(&self, thread: Option<ThreadId>, panel: Option<&str>) -> Option<Of> {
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

pub(crate) fn render_typed<H: ViewHost>(
    host: &mut H,
    typed: Typed,
    key: &str,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let typed = Rc::new(typed);
    let clicked = host.view_now();
    let place = format!("typed-{key}/");
    let its = typed.key(&place, clicked.as_ref());
    let draft = host.draft_of_typed(&typed);
    let field = match host.inputs_in_view().get(&its) {
        Some(field) => field.clone(),
        None => {
            let (label, initial) = (typed.label.clone(), typed.initial.clone());
            let field = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(label)
                    .default_value(initial)
            });
            host.subscribe_typed(
                TypedSubscription {
                    field: &field,
                    its: its.clone(),
                    typed: typed.clone(),
                    clicked: clicked.clone(),
                    draft: draft.clone(),
                },
                window,
                cx,
            );
            field
        }
    };
    if let Some(draft) = &draft {
        let hub = host.hub();
        crate::draft_field::sync_input_from_draft(&field, draft, &hub, window, cx);
    }
    let fields = host.inputs_in_view();
    fields.retain(|key, _| !key.starts_with(&place));
    fields.insert(its.clone(), field.clone());
    let weight = match typed.is_main {
        true => Weight::Main,
        false => Weight::Plain,
    };
    let id = SharedString::from(format!("send-{key}"));
    let input = ui::input(&field).aria_label(typed.label.clone());
    let (label, is_inside) = (typed.label.clone(), typed.is_sent_from_inside);
    let holes = host.holes();
    let send = match is_inside {
        true => ui::icon_button(id, "arrow-up", typed.button.clone(), &holes, cx),
        false => ui::button(id, typed.button.clone(), weight, cx),
    };
    let waits = host.waits_in_view(cx);
    let on_send = host.on_send_typed(its, typed, clicked);
    let send = send
        .when(waits, |button| button.opacity(0.6))
        .on_click(move |_, window, cx| on_send(window, cx));
    if is_inside {
        return ui_inspector::field(label, input.ends_with(send));
    }
    let input = ui_inspector::field(label, input);
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_1().min_w_0().child(input))
        .child(send)
}

impl Shell {
    pub(super) fn hub_types(&self, of: &Of, field: &Entity<InputState>, cx: &mut Context<Self>) {
        crate::draft_field::sync_input_to_draft(field, of, &self.hub, cx);
    }

    pub(super) fn send_typed(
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
        let Some(text) = crate::draft_field::input_text_for_submit(&field, cx) else {
            return;
        };
        let action = match typed.sends.takes(&text) {
            Ok(action) => action,
            Err(why) if why.is_empty() => return,
            Err(why) => return self.cant(format!("{} {why}.", typed.label), cx),
        };
        let (initial, clicked) = (typed.initial.clone(), clicked.clone());
        let sends = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if !shell.at.draws_in_an_account() {
                field.update(cx, |field, cx| {
                    field.set_value(initial.clone(), window, cx);
                });
            }
            shell.acts(action.clone(), None, &clicked, window, cx);
        };
        self.once_sure(
            typed.confirm.as_deref(),
            typed.danger,
            &typed.button,
            sends,
            window,
            cx,
        );
    }

    #[expect(clippy::too_many_arguments, reason = "action confirmation context")]
    pub(super) fn acts_once_sure(
        &mut self,
        action: Value,
        confirm: Option<&str>,
        danger: bool,
        button: &str,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clicked = clicked.clone();
        let acts = move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            shell.acts(action.clone(), None, &clicked, window, cx);
        };
        self.once_sure(confirm, danger, button, acts, window, cx);
    }

    fn once_sure(
        &mut self,
        confirm: Option<&str>,
        danger: bool,
        button: &str,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match confirm {
            Some(question) if danger => {
                self.confirm_removal(
                    question.to_owned(),
                    "",
                    vec![],
                    button,
                    then(run),
                    window,
                    cx,
                );
            }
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
