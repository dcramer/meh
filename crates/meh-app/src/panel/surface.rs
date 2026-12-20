use super::in_project;
use crate::shell::{At, Shell};
use gpui_kit::{component::input::InputState, *};
use serde_json::Value;
use std::collections::BTreeMap;

pub type InputsInView = BTreeMap<String, Entity<InputState>>;

impl Shell {
    pub(super) fn look_at(
        &mut self,
        open: impl Into<Option<Value>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = open.into();
        match self.at {
            At::Extension(..) => self.look_in_page(open.unwrap_or_default(), window, cx),
            At::ExtensionSettings(_) => self.look_in_its_settings(open, window, cx),
            _ => self.show_tool(open.unwrap_or_default(), window, cx),
        }
    }

    pub(super) fn acts(&mut self, action: Value, window: &mut Window, cx: &mut Context<Self>) {
        match self.at {
            At::Extension(..) => {}
            At::ExtensionSettings(id) => self.act_in_its_settings(id, &action, window, cx),
            _ => self.run_tool(action, window, cx),
        }
    }

    pub(super) fn waits_in_view(&self) -> bool {
        match self.at {
            At::Extension(..) => false,
            At::ExtensionSettings(_) => self.fields.its_view.waits(),
            _ => self.side.waiting,
        }
    }

    pub(super) fn picked_in_view(&self, key: &str) -> Option<Option<&Value>> {
        match self.at {
            At::ExtensionSettings(_) => self.fields.its_view.picked_in(key),
            _ => None,
        }
    }

    pub(super) fn is_slow_in_view(&self) -> bool {
        matches!(self.at, At::ExtensionSettings(_)) && self.fields.its_view.is_slow()
    }

    pub(super) fn inputs_in_view(&mut self) -> &mut InputsInView {
        match self.at {
            At::Extension(..) | At::ExtensionSettings(_) => &mut self.fields.in_view,
            _ => &mut self.side.fields,
        }
    }

    pub(super) fn scroll_in_view(&mut self) -> ScrollHandle {
        let page = self.page_on_screen().map(|page| page.scroll.clone());
        page.unwrap_or_else(|| self.side.scroll.clone())
    }

    pub(super) fn arrives_in_view(&mut self) -> bool {
        let page = self.page_on_screen();
        page.is_some_and(|page| std::mem::take(&mut page.arrives))
    }

    pub(super) fn room_in_view(&self, window: &Window) -> f32 {
        let widths = self.widths(window);
        match self.at {
            At::Extension(..) => widths.beside_sidebar() - 2. * in_project::AROUND,
            _ if self.is_side_alone(window) => widths.beside_sidebar() - 2. * super::AROUND,
            _ => widths.panel() - 2. * super::AROUND,
        }
    }
}
