mod buttons;
mod dialog;
mod lines;
mod page;
mod repositories;
mod runs_on;

pub use buttons::{State as Shown, Take};
pub use lines::asked;

use crate::{
    look::{button_ground, look},
    names::Named as _,
    over::then,
    rows::{Head, group, needs_you, section, section_of},
    settings::search::Search,
    shell::{At, Shell},
    table::{Table, TableRow, small},
    ui::{self, Weight},
    update_ring,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{acts::LooksForUpdates, devices::Shows as Ring, query::Shows, sidebar::Page};
use meh_link::{
    api::{
        extensions::shown::{Extensions, Row as Listed, Says, Tone, Update, UpdateAll},
        settings::Change,
    },
    shared::State,
    stops::what_turning_off_stops,
};
use meh_proto::extension::ExtensionId;

fn is_there(state: &State, row: &Listed) -> bool {
    let is_kept = state.has_extension(&row.id) && state.shows(&row.id);
    is_kept || !row.opens
}

fn why_not<T>(shown: &Shows<T>, cx: &App) -> Option<AnyElement> {
    if matches!(shown, Shows::NotYet { is_slow: true }) {
        return Some(ui::busy("Loading", cx));
    }
    let why = shown.why_not()?;
    Some(ui::quiet(why, cx).into_any_element())
}

#[derive(Clone, Copy)]
struct Columns {
    table: Table,
    width: f32,
}

impl Columns {
    fn new(width: f32) -> Self {
        Self {
            table: Table::for_width(width).single_line(),
            width,
        }
    }

    fn details(self, opens: bool) -> Div {
        let width = if self.table.is_wide {
            self.width - 250. - if opens { 36. } else { 0. }
        } else {
            self.width * 0.54
        };
        div()
            .flex()
            .flex_none()
            .w(px(width))
            .items_center()
            .gap(px(12.))
    }
}

fn matches_search(it: &Listed, search: &Search) -> bool {
    let says = it.says.as_ref().map(|it| it.words.as_str());
    search.finds(
        &it.name,
        &[
            Some(&it.kind),
            Some(&it.about),
            it.repository.as_deref(),
            says,
        ],
    )
}

impl Shell {
    pub fn render_extensions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shown = self.extensions();
        let trouble = why_not(&shown, cx);
        let head = Head::new("Extensions");
        let Some(all) = shown.here() else {
            return [head.render()].into_iter().chain(trouble).collect();
        };
        let mut head = head.beside(all.is_experimental.then(|| ui::experimental(cx)));
        if let Some(updates) = self.updates_all(all, cx) {
            head = head.action(updates);
        }
        if all.can_add_repository {
            head = head.action(self.check_extensions(cx));
        }
        let mut content = vec![head.render()];
        if all.can_add_repository || !all.repositories.is_empty() {
            content.push(self.repositories_row(all, cx));
        }
        let search = self.search_in_heading(Page::Extensions, window, cx);
        let columns = Columns::new(self.room_on_a_page(window));
        let mut added = Vec::new();
        let mut more = Vec::new();
        let mut more_title = String::new();
        for section in &all.sections {
            let mut labelled = false;
            for it in &section.rows {
                if !is_there(&self.hub.read(cx).index.state, it) || !matches_search(it, &search) {
                    continue;
                }
                let row = self.render_extension(it, columns, cx);
                if it.opens {
                    if !labelled {
                        added.push(columns.table.label(&section.title, cx));
                        labelled = true;
                    }
                    added.push(row);
                } else {
                    more_title.clone_from(&section.title);
                    more.push(row);
                }
            }
        }
        let search = div().w(px(220.)).max_w_full().children(search.field);
        if added.is_empty() && !more.is_empty() {
            content.push(section_of(more_title, search, group(more)));
        } else {
            let rows = if added.is_empty() {
                ui::nothing_found(cx)
            } else {
                group(added)
            };
            content.push(section_of("Added", search, rows));
            if !more.is_empty() {
                content.push(section(more_title, more));
            }
        }
        content.extend(trouble);
        content
    }

    fn check_extensions(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let busy = self.is_doing(|_: &LooksForUpdates| true, cx);
        let icon = ui::working(busy, Weight::Plain, cx).unwrap_or_else(|| {
            ui::icon("refresh-cw")
                .text_color(look(cx).quiet)
                .into_any_element()
        });
        ui::icon_button_with(
            icon,
            "check-extensions",
            "Check for updates",
            &self.holes,
            cx,
        )
        .bg(button_ground(&look(cx)))
        .on_click(cx.listener(|shell, _, _, cx| shell.does(LooksForUpdates, cx)))
    }

    fn detail_cell(&self, id: &str, about: &str, says: Option<&Says>, cx: &App) -> Stateful<Div> {
        let words = says.map_or(about, |says| &says.words).to_owned();
        let loud = says.is_some_and(|it| matches!(it.tone, Tone::NeedsYou | Tone::Failed));
        ui::quiet(words.clone(), cx)
            .id(SharedString::from(format!("about-{id}")))
            .flex_1()
            .min_w_0()
            .truncate()
            .when(loud, |cell| cell.text_color(look(cx).text))
            .tooltip(ui::tip(words, &self.holes))
    }

    fn render_extension(
        &self,
        it: &Listed,
        columns: Columns,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id: Option<ExtensionId> = it.id.parse().ok().filter(|_| it.opens);
        let notice = it.button.as_ref().and_then(|button| button.notice.as_ref());
        let says = notice.or(it.says.as_ref());
        let mut beside = Vec::new();
        if it.is_experimental {
            beside.push(self.experimental_sign(&it.id, cx).into_any_element());
        }
        let mut details = columns.details(id.is_some());
        let repository = it.repository.as_ref().filter(|_| notice.is_none());
        let show_detail = columns.table.is_wide || repository.is_none() || says.is_some();
        if show_detail {
            details = details.child(self.detail_cell(&it.id, &it.about, says, cx));
        }
        if let Some(name) = repository {
            let source = small(name.clone(), cx)
                .id(SharedString::from(format!("from-{}", it.id)))
                .min_w_0()
                .truncate()
                .tooltip(ui::tip(name.clone(), &self.holes));
            let source = if columns.table.is_wide {
                source.flex_none().w(px(if it.opens { 124. } else { 104. }))
            } else {
                source.flex_1()
            };
            details = details.child(source);
        }
        let sign = if notice.is_some() {
            None
        } else {
            self.how_it_stands(it, cx)
                .or_else(|| self.update_sign(it, cx))
        };
        let button = it
            .button
            .as_ref()
            .and_then(|button| self.drawn_button(button, &it.id, Weight::Plain, cx));
        let button = button.map(|button| {
            button
                .when(notice.is_some(), |button| button.child(needs_you(cx)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        });
        let has_action = sign.is_some() || button.is_some();
        let action = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .when(!it.opens && columns.table.is_wide, |cell| {
                cell.min_w(px(50.))
            })
            .children(sign)
            .children(button);
        if has_action {
            details = details.child(action);
        }
        let row = TableRow {
            id: SharedString::from(format!("extension-{}", it.id)),
            name: it.name.clone(),
            icon: ui::icon(&it.icon).text_color(look(cx).quiet),
            beside,
            cells: vec![details.into_any_element()],
            chevron: id.map(|_| "chevron-right"),
            is_nested: false,
            is_faint: false,
        };
        columns
            .table
            .row(row, &self.holes, cx)
            .when_some(id, |row, id| {
                row.role(Role::Link)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.go(At::ExtensionSettings(id), window, cx);
                    }))
            })
    }

    fn how_it_stands(&self, it: &Listed, cx: &App) -> Option<Stateful<Div>> {
        let Says { tone, words } = it.says.clone()?;
        let sign = match tone {
            Tone::Working => ui::spinner(&look(cx)),
            Tone::NeedsYou => needs_you(cx).into_any_element(),
            Tone::Failed => needs_you(cx).bg(look(cx).failed).into_any_element(),
            Tone::Note | Tone::Done => return None,
        };
        Some(self.sign_of(&it.id, words, sign))
    }

    fn sign_of(&self, id: &str, words: String, sign: impl IntoElement) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!("how-it-stands-{id}")))
            .role(Role::Image)
            .named(words.clone())
            .flex_none()
            .tooltip(ui::tip(words, &self.holes))
            .child(sign)
    }

    pub fn change_agents(
        &mut self,
        change: Change,
        asks: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let Some(stops) = what_turning_off_stops(index, &change, meh_client::now_ms()) else {
            return self.change(change, cx);
        };
        self.confirm(
            asks,
            stops,
            "Turn off",
            then(move |shell, _, cx| shell.change(change.clone(), cx)),
            window,
            cx,
        );
    }

    fn experimental_sign(&self, id: &str, cx: &App) -> Stateful<Div> {
        const WORDS: &str = "Experimental";
        let icon = ui::icon("flask-conical").size(px(13.));
        div()
            .id(SharedString::from(format!("{WORDS}-{id}")))
            .role(Role::Image)
            .named(WORDS)
            .flex_none()
            .tooltip(ui::tip(WORDS, &self.holes))
            .child(icon.text_color(look(cx).quiet))
    }

    fn update_sign(&self, it: &Listed, cx: &App) -> Option<Stateful<Div>> {
        let (shows, words) = if it.update == Some(Update::Updated) {
            (Ring::Updated, "Updated")
        } else if self.fields.extensions.is_going(&it.id, Take::Update) {
            (Ring::Restarting, "Updating")
        } else {
            it.update?;
            (Ring::Ready, "Has an update")
        };
        let ring = update_ring::draw(shows, 0., format!("ring-{}", it.id), cx);
        let key = SharedString::from(format!("update-{}", it.id));
        Some(update_ring::still(ring, key, words, &self.holes))
    }

    fn updates_all(&self, all: &Extensions, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let UpdateAll { now, asks } = all.update_all.clone()?;
        let asked = asks.iter().flat_map(|its| its.does.adds());
        let each: Vec<_> = now.iter().chain(asked).cloned().collect();
        (!self.fields.extensions.is_updating(&each)).then(|| {
            ui::button("update-all", "Update all", Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    if !now.is_empty() {
                        shell.takes(now.clone(), window, cx);
                    }
                    if let Some(asks) = &asks {
                        shell.press(asks.clone(), window, cx);
                    }
                },
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::{Kept, Package};
    use std::prelude::v1::test;

    #[test]
    fn search_includes_the_source_and_reason_even_for_an_unusable_extension() {
        let mut row = Listed {
            name: "Coverage".into(),
            kind: "Panel".into(),
            repository: Some("acme/tools".into()),
            says: Some(Says {
                tone: Tone::Failed,
                words: "Update meh".into(),
            }),
            ..Listed::default()
        };
        let finds = |row: &Listed, typed: &str| {
            matches_search(
                row,
                &Search {
                    typed: typed.into(),
                    field: None,
                },
            )
        };
        for opens in [true, false] {
            row.opens = opens;
            for text in ["coverage", "Panel", "Acme", "update"] {
                assert!(finds(&row, text), "{text}");
            }
            assert!(!finds(&row, "unrelated"));
        }
    }

    #[test]
    fn one_you_removed_is_gone_before_the_gateway_says_so() {
        let mut state = State::default();
        for id in ["graph", "own:toy"] {
            let kept = Kept::without_files(&Package::new("{}", ""));
            state.extensions.insert(id.to_owned(), kept);
        }
        let row = |id: &str, opens| Listed {
            id: id.to_owned(),
            opens,
            ..Listed::default()
        };
        for id in ["graph", "own:toy"] {
            assert!(is_there(&state, &row(id, true)), "{id}");
            state.remove_extension(id, 1).unwrap();
            assert!(!is_there(&state, &row(id, true)), "{id}");
            assert!(is_there(&state, &row(id, false)), "{id} can be added");
        }
    }
}
