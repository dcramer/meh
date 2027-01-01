use crate::{
    overlays::Overlay,
    shell::Shell,
    theme::{button_pointed_at, look},
    ui::{self, Spots},
    ui_inspector::Named as _,
};
use gpui_kit::{component::FocusTrapElement as _, prelude::FluentBuilder as _, *};
use meh_link::icons::GLYPHS;
use std::rc::Rc;

const COLUMNS: usize = 12;
const CELL: Pixels = px(32.);
const ICON: Pixels = px(18.);
const PADDING: Pixels = px(6.);
const MARGIN: Pixels = px(8.);
const NAME_HEIGHT: Pixels = px(24.);

pub type PickIcon = Rc<dyn Fn(&mut Shell, Option<&'static str>, &mut Window, &mut Context<Shell>)>;

pub struct IconPicker {
    opened: usize,
    opener: ElementId,
    current: Option<&'static str>,
    at: usize,
    columns: usize,
    scroll: ScrollHandle,
    pick: PickIcon,
}

impl IconPicker {
    fn step(&mut self, by: isize) {
        if let Some(at) = self.at.checked_add_signed(by)
            && at < GLYPHS.len()
        {
            self.at = at;
            self.scroll.scroll_to_item(at / self.columns);
        }
    }
}

fn fitting_columns(window: &Window) -> usize {
    let room = window.viewport_size().width - (MARGIN + PADDING + px(1.)) * 2.;
    ((room / CELL) as usize).clamp(1, COLUMNS)
}

pub fn glyph_name(glyph: &str) -> String {
    let words = glyph.split('-');
    let words = words.filter(|word| {
        !matches!(
            *word,
            "2" | "circle" | "column" | "conical" | "pine" | "round" | "xml"
        )
    });
    meh_link::copy::sentence(&words.collect::<Vec<_>>().join(" "))
        .trim_end_matches('.')
        .to_owned()
}

impl Shell {
    pub fn open_icon_picker(
        &mut self,
        opener: impl Into<ElementId>,
        current: Option<&'static str>,
        pick: PickIcon,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.make_way(window, cx);
        self.list_focus.focus(window, cx);
        let at = GLYPHS.iter().position(|glyph| Some(*glyph) == current);
        self.over = Some(Overlay::Icons(IconPicker {
            opened: self.next_opened(),
            opener: opener.into(),
            current,
            at: at.unwrap_or(0),
            columns: fitting_columns(window),
            scroll: ScrollHandle::new(),
            pick,
        }));
        cx.notify();
    }

    pub fn step_icon(&mut self, rows: isize, columns: isize, cx: &mut Context<Self>) -> bool {
        let Some(Overlay::Icons(picker)) = &mut self.over else {
            return false;
        };
        picker.step(rows * picker.columns as isize + columns);
        cx.notify();
        true
    }

    pub fn take_icon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay::Icons(picker)) = &self.over {
            self.pick_icon(GLYPHS[picker.at], window, cx);
        }
    }

    fn pick_icon(&mut self, glyph: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Icons(picker)) = &self.over else {
            return;
        };
        let picked = (picker.current != Some(glyph)).then_some(glyph);
        let pick = picker.pick.clone();
        self.dismiss(window, cx);
        pick(self, picked, window, cx);
    }

    fn point_at_icon(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(Overlay::Icons(picker)) = &mut self.over
            && picker.at != at
        {
            picker.at = at;
            cx.notify();
        }
    }

    pub fn render_icon_picker(
        &self,
        picker: &IconPicker,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icons = GLYPHS.iter().enumerate().map(|(at, glyph)| {
            let id = SharedString::from(format!("icon-{glyph}"));
            let is_current = picker.current == Some(*glyph);
            let look = look(cx);
            let tone = if is_current { look.text } else { look.quiet };
            let icon = ui::icon(glyph).size(ICON).text_color(tone);
            let cell = ui::icon_button_with(icon, id, glyph_name(glyph), &self.holes, cx)
                .tab_stop(false)
                .aria_selected(is_current)
                .when(is_current, |cell| cell.bg(look.raise_3))
                .when(picker.at == at, |cell| cell.bg(button_pointed_at(&look)));
            div()
                .flex()
                .flex_none()
                .size(CELL)
                .items_center()
                .justify_center()
                .on_mouse_move(cx.listener(move |shell, _, _, cx| shell.point_at_icon(at, cx)))
                .child(cell.on_click(cx.listener(move |shell, _, window, cx| {
                    shell.pick_icon(glyph, window, cx);
                })))
                .into_any_element()
        });
        let mut icons: Vec<_> = icons.collect();
        let mut rows = Vec::new();
        while !icons.is_empty() {
            let rest = icons.split_off(picker.columns.min(icons.len()));
            rows.push(div().flex().flex_none().children(icons));
            icons = rest;
        }
        let frame = (MARGIN + PADDING + px(1.)) * 2. + NAME_HEIGHT;
        let most = (window.viewport_size().height - frame).max(CELL);
        let opener = picker.opener.clone();
        let popup = ui::popup(cx)
            .id("icon-picker")
            .key_context("List IconGrid")
            .role(Role::Dialog)
            .named("Icons")
            .focus_trap("icon-picker", &self.list_focus)
            .p(PADDING)
            .child(
                div()
                    .id("icon-rows")
                    .flex()
                    .flex_col()
                    .max_h(most)
                    .overflow_y_scroll()
                    .track_scroll(&picker.scroll)
                    .children(rows),
            )
            .child(
                div()
                    .h(NAME_HEIGHT)
                    .px(PADDING)
                    .flex()
                    .items_center()
                    .text_size(ui::text::NOTE)
                    .text_color(look(cx).quiet)
                    .child(glyph_name(GLYPHS[picker.at])),
            )
            .on_mouse_down_out(
                cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                    if !shell.spots.has(opener.clone(), event.position) {
                        shell.dismiss(window, cx);
                    }
                }),
            );
        let popup = ui::float(popup, ("icon-picker", picker.opened), &self.holes, cx);
        anchored()
            .position(self.spots.menu_from_the_left(picker.opener.clone()))
            .snap_to_window_with_margin(MARGIN)
            .child(popup)
            .into_any_element()
    }
}

pub fn opener(id: &'static str, spots: &Spots, cx: &App) -> Stateful<Div> {
    ui::button(id, "Icon…", ui::Weight::Plain, cx)
        .relative()
        .child(spots.record_borderless(id.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn every_icon_has_its_own_name_and_fills_the_last_row() {
        let names: std::collections::BTreeSet<_> = GLYPHS.iter().map(|it| glyph_name(it)).collect();
        assert_eq!(names.len(), GLYPHS.len());
        assert!(names.contains("Shopping cart") && names.contains("Flask"));
        assert_eq!(GLYPHS.len() % COLUMNS, 0);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod window_tests {
    use super::*;
    use crate::linux::mock_shell::{draws, runs_in_a_window};
    use meh_client_mock::Scenario;
    use std::{cell::RefCell, prelude::v1::test};

    const ITS_NAME: &str =
        "icon_picker::window_tests::keys_move_pick_clear_and_leave_without_a_change";

    #[test]
    fn keys_move_pick_clear_and_leave_without_a_change() {
        runs_in_a_window(ITS_NAME, Scenario::Typical, async |shell, window, cx| {
            let picked = Rc::new(RefCell::new(Vec::new()));
            for (current, keys) in [
                ("house", ["down", "right", "enter"].as_slice()),
                ("brain", &["enter"]),
                ("brain", &["up", "left", "left", "escape"]),
            ] {
                let picks = picked.clone();
                let opens = window.update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        let pick: PickIcon =
                            Rc::new(move |_, glyph, _, _| picks.borrow_mut().push(glyph));
                        shell.open_icon_picker("icon", Some(current), pick, window, cx);
                    });
                });
                opens.unwrap();
                draws(2, window, cx).await;
                for key in keys {
                    let presses = window.update(cx, |_, window, cx| {
                        window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx)
                    });
                    assert!(presses.unwrap(), "{key}");
                    draws(1, window, cx).await;
                }
                let is_closed = cx.update(|cx| shell.read(cx).over.is_none());
                assert!(is_closed, "{keys:?}");
            }
            assert_eq!(*picked.borrow(), [Some("brain"), None]);
        });
    }

    #[test]
    fn closing_a_tab_by_key_closes_the_icons_first() {
        let name = "icon_picker::window_tests::closing_a_tab_by_key_closes_the_icons_first";
        runs_in_a_window(name, Scenario::Typical, async |shell, window, cx| {
            let closes = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let tabs = shell.side.tabs.split_active_key().cloned();
                    let pick: PickIcon = Rc::new(|_, _, _, _| panic!("nothing was picked"));
                    shell.open_icon_picker("icon", None, pick, window, cx);
                    assert!(shell.close_active_tab(window, cx));
                    (
                        shell.over.is_none(),
                        tabs == shell.side.tabs.split_active_key().cloned(),
                    )
                })
            });
            assert_eq!(closes.unwrap(), (true, true));
        });
    }
}
