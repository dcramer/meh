use crate::{
    Confirm, Down, Up,
    look::look,
    names::{self, Named as _},
    rows::Head,
    settings::about::LICENSES,
    shell::{At, Shell},
    ui::{self, Lit as _},
};
use gpui_kit::{
    component::{
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
    },
    *,
};
use meh_client::{
    licenses::{Package, without_centering},
    words,
};
use std::collections::BTreeSet;

const DRAWN_BEYOND_THE_EDGES: Pixels = px(400.);

enum Row {
    Heading(&'static str),
    Package(usize),
    Nothing,
}

pub struct LicenseList {
    shell: WeakEntity<Shell>,
    search: Entity<InputState>,
    rows: Vec<Row>,
    open_packages: BTreeSet<usize>,
    chosen_row: Option<usize>,
    drawn_rows: ListState,
}

impl LicenseList {
    pub fn new(shell: WeakEntity<Shell>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let count = words::count(LICENSES.packages.len() as u64, "package");
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(format!("Search {count}")));
        cx.subscribe(&search, |list, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                list.show_found(cx);
            }
        })
        .detach();
        let mut list = Self {
            shell,
            search,
            rows: vec![],
            open_packages: BTreeSet::new(),
            chosen_row: None,
            drawn_rows: ListState::new(0, ListAlignment::Top, DRAWN_BEYOND_THE_EDGES),
        };
        list.show_found(cx);
        list
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |field, cx| field.focus(window, cx));
    }

    fn show_found(&mut self, cx: &mut Context<Self>) {
        let found = LICENSES.search(&self.search.read(cx).value());
        self.rows.clear();
        let groups = [
            ("In the app and mehd", found.in_meh),
            ("Installed by meh", found.installed_by_meh),
        ];
        for (name, packages) in groups {
            if !packages.is_empty() {
                self.rows.push(Row::Heading(name));
                self.rows.extend(packages.into_iter().map(Row::Package));
            }
        }
        if self.rows.is_empty() {
            self.rows.push(Row::Nothing);
        }
        self.chosen_row = None;
        self.drawn_rows.reset(self.rows.len());
        cx.notify();
    }

    fn open_or_close(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(Row::Package(package)) = self.rows.get(row) else {
            return;
        };
        if !self.open_packages.remove(package) {
            self.open_packages.insert(*package);
        }
        self.drawn_rows.remeasure_items(row..row + 1);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let is_package = |at: &usize| matches!(self.rows.get(*at), Some(Row::Package(_)));
        let next = match (self.chosen_row, by > 0) {
            (None, true) => (0..self.rows.len()).find(is_package),
            (Some(at), true) => (at + 1..self.rows.len()).find(is_package),
            (Some(at), false) => (0..at).rev().find(is_package),
            (None, false) => None,
        };
        if let Some(next) = next {
            self.chosen_row = Some(next);
            self.drawn_rows.scroll_to_reveal_item(next);
            cx.notify();
        }
    }

    fn scroll_to_top(&self, row: usize) {
        self.drawn_rows.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
    }

    fn scroll_by_page(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let height = self.drawn_rows.viewport_bounds().size.height - px(40.);
        let by = match event.keystroke.key.as_str() {
            "pagedown" => height,
            "pageup" => -height,
            _ => return,
        };
        self.drawn_rows.scroll_by(by);
        cx.stop_propagation();
        cx.notify();
    }

    fn render_row(&mut self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let content = match self.rows.get(row) {
            Some(Row::Heading(name)) => div()
                .pt(px(if row == 0 { 4. } else { 22. }))
                .pb(px(6.))
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(*name)
                .into_any_element(),
            Some(Row::Package(package)) => {
                let package = *package;
                let open = self.open_packages.contains(&package);
                let chosen = self.chosen_row == Some(row);
                self.render_package(row, &LICENSES.packages[package], open, chosen, cx)
            }
            Some(Row::Nothing) => ui::quiet("Nothing by that name.", cx)
                .py(px(8.))
                .into_any_element(),
            None => return Empty.into_any_element(),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .text_color(look.text)
            .child(div().w_full().max_w(px(748.)).px(px(24.)).child(content))
            .into_any_element()
    }

    fn render_package(
        &self,
        row: usize,
        package: &'static Package,
        open: bool,
        chosen: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let head = div()
            .id(("package", row))
            .role(Role::Button)
            .named(package.name.clone())
            .flex()
            .items_start()
            .gap(px(8.))
            .mx(px(-10.))
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .cursor_pointer()
            .lit(chosen.then_some(look.raise_3), look.raise_2)
            .child(
                ui::icon(if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                })
                .size(px(13.))
                .mt(px(5.))
                .flex_none()
                .text_color(look.quiet),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x(px(8.))
                    .child(div().max_w_full().child(package.name.as_str()))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(look.faint)
                            .child(package.version.as_str()),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(look.quiet)
                            .child(package.license.as_str()),
                    ),
            )
            .on_click(cx.listener(move |list, _, _, cx| {
                list.chosen_row = None;
                list.open_or_close(row, cx);
            }));
        let body = open.then(|| {
            let by = package.by.as_ref().map(|by| format!(" It's by {by}."));
            let note = package.standard_text.then(|| {
                format!(
                    "It comes without a copy of its license, so this is the standard text.{}",
                    by.unwrap_or_default()
                )
            });
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .pl(px(11.))
                .pt(px(6.))
                .pb(px(16.))
                .children(note.map(|note| ui::quiet(note, cx).text_color(look.text)))
                .children(LICENSES.texts(package).map(|text| {
                    div()
                        .text_size(px(12.))
                        .line_height(relative(1.5))
                        .text_color(look.quiet)
                        .child(without_centering(text))
                }))
        });
        div().child(head).children(body).into_any_element()
    }
}

impl Render for LicenseList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let search = Input::new(&self.search)
            .cleanable(true)
            .aria_label("Search packages");
        let rows = list(
            self.drawn_rows.clone(),
            cx.processor(|list: &mut Self, row, _, cx| list.render_row(row, cx)),
        );
        div()
            .key_context("List")
            .size_full()
            .flex()
            .flex_col()
            .text_color(look.text)
            .on_action(cx.listener(|list, _: &Up, _, cx| list.step(-1, cx)))
            .on_action(cx.listener(|list, _: &Down, _, cx| list.step(1, cx)))
            .on_action(cx.listener(|list, _: &Confirm, _, cx| {
                if let Some(chosen) = list.chosen_row {
                    list.open_or_close(chosen, cx);
                    list.scroll_to_top(chosen);
                }
            }))
            .capture_key_down(cx.listener(|list, event, _, cx| list.scroll_by_page(event, cx)))
            .child(
                div().flex_none().w_full().flex().justify_center().child(
                    div()
                        .w_full()
                        .max_w(px(748.))
                        .px(px(24.))
                        .pt(px(28.))
                        .pb(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(
                            Head::new("Licenses")
                                .below(At::Licenses, &self.shell, cx)
                                .render(),
                        )
                        .child(names::field("Search packages", search)),
                ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(rows.size_full())
                    .vertical_scrollbar(&self.drawn_rows),
            )
    }
}

impl Shell {
    pub fn render_licenses(&self) -> AnyElement {
        debug_assert_eq!(self.at, At::Licenses);
        let list = self.fields.licenses.clone();
        div().size_full().children(list).into_any_element()
    }
}
