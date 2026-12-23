use super::its_view::DrawnBy;
use crate::shell::{At, Shell};
use gpui_kit::{component::input::InputState, *};
use meh_client::drafts::Posted;
use serde_json::Value;
use std::collections::BTreeMap;

pub type Clicked = Option<DrawnBy>;
pub type InputsInView = BTreeMap<String, Entity<InputState>>;

impl Shell {
    pub(super) fn look_at(
        &mut self,
        open: impl Into<Option<Value>>,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = open.into();
        match self.at {
            At::Extension(..) => self.look_in_page(open.unwrap_or_default(), window, cx),
            at if at.draws_in_an_account() => {
                self.looks_in_its_view(open, clicked.as_ref(), window, cx)
            }
            _ => {
                let open = open.unwrap_or_default();
                match self.is_a_file(&open, cx).zip(self.side.thread) {
                    Some((path, thread)) => self.open_file(thread, path, window, cx),
                    None => self.show_tool(open, window, cx),
                }
            }
        }
    }

    pub(super) fn acts(
        &mut self,
        action: Value,
        said: Option<Posted>,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.at {
            At::Extension(..) => {}
            at if at.draws_in_an_account() => {
                self.act_in_its_settings(&action, clicked.as_ref(), window, cx)
            }
            _ => self.run_tool(action, said, window, cx),
        }
    }

    pub(super) fn view_now(&self) -> Clicked {
        let draws = self.at.draws_in_an_account();
        draws.then(|| self.fields.its_view.drawn_by()).flatten()
    }

    pub(super) fn waits_in_view(&self) -> bool {
        match self.at {
            At::Extension(..) => false,
            at if at.draws_in_an_account() => self.fields.its_view.waits(),
            _ => self.side.waiting,
        }
    }

    pub(super) fn picked_in_view(&self, key: &str) -> Option<Option<&Value>> {
        match self.at {
            at if at.draws_in_an_account() => self.fields.its_view.picked_in(key),
            _ => None,
        }
    }

    pub(super) fn is_slow_in_view(&self) -> bool {
        self.at.draws_in_an_account() && self.fields.its_view.is_slow()
    }

    pub(super) fn inputs_in_view(&mut self) -> &mut InputsInView {
        match self.at {
            At::Extension(..) => &mut self.fields.in_view,
            at if at.draws_in_an_account() => &mut self.fields.in_view,
            _ => &mut self.side.fields,
        }
    }
}
