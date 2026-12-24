mod buttons;
mod dialog;
mod lines;
mod page;
mod runs_on;

pub use buttons::{State as Shown, Take};
pub use lines::asked;

use crate::{
    look::look,
    names::Named as _,
    over::then,
    rows::{Head, Row, needs_you, section},
    settings::warnings::{self, Warnings},
    shell::{At, Shell},
    ui::{self, Weight},
    update_ring,
};
use gpui_kit::*;
use meh_client::{devices::Shows as Ring, query::Shows};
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

impl Shell {
    pub fn render_extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.extensions();
        let trouble = why_not(&shown, cx);
        let head = Head::new("Extensions");
        let Some(all) = shown.here() else {
            return [head.render()].into_iter().chain(trouble).collect();
        };
        let head = head.beside(all.is_experimental.then(|| ui::experimental(cx)));
        let head = match self.updates_all(all, cx) {
            Some(updates) => head.action(updates),
            None => head,
        };
        let state = &self.hub.read(cx).index.state;
        let sections = all.sections.iter().map(|its| {
            let rows = its.rows.iter().filter(|row| is_there(state, row));
            let rows: Vec<_> = rows.collect();
            (its.title.clone(), rows)
        });
        let sections: Vec<_> = sections.filter(|(_, rows)| !rows.is_empty()).collect();
        let sections = sections.into_iter().map(|(title, rows)| {
            let rows = rows.into_iter().map(|it| self.render_extension(it, cx));
            section(title, rows.collect::<Vec<_>>())
        });
        let sections: Vec<_> = sections.collect();
        let hint = all.hint.clone();
        let hint = hint.map(|how| ui::quiet(how, cx).into_any_element());
        let all = [head.render()].into_iter().chain(sections);
        all.chain(trouble).chain(hint).collect()
    }

    fn render_extension(&self, it: &Listed, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = Row::new(it.name.clone());
        let row = match it.opens {
            true => row.in_brief(),
            false => row.slim(),
        };
        let row = row
            .a_thing()
            .lead(ui::icon(&it.icon).text_color(look(cx).quiet))
            .detail(it.about.clone())
            .beside(
                it.is_experimental
                    .then(|| self.experimental_sign(&it.id, cx)),
            )
            .show_some(self.update_sign(it, cx))
            .show_some(self.how_it_stands(it, cx));
        if !it.opens && self.fields.extensions.is_going(&it.id, Take::Add) {
            return row.show(ui::busy("Adding", cx)).render(cx);
        }
        let button = it.button.as_ref();
        let button = button.and_then(|its| self.drawn_button(its, &it.id, Weight::Plain, cx));
        let row = match button {
            Some(button) => row.control(button),
            None => row,
        };
        let id: Option<ExtensionId> = it.id.parse().ok().filter(|_| it.opens);
        let row = match id {
            Some(id) => row.opens(
                SharedString::from(format!("extension-{}", it.id)),
                cx.listener(move |shell, _, window, cx| {
                    shell.go(At::ExtensionSettings(id), window, cx);
                }),
            ),
            None => row,
        };
        row.render(cx)
    }

    fn how_it_stands(&self, it: &Listed, cx: &App) -> Option<Stateful<Div>> {
        let Says { tone, words } = it.says.clone()?;
        let tone = match tone {
            Tone::Working => {
                return Some(self.sign_of(&it.id, words, ui::spinner(&look(cx))));
            }
            Tone::NeedsYou => return Some(self.sign_of(&it.id, words, needs_you(cx))),
            Tone::Failed => warnings::Tone::Failed,
            Tone::Note | Tone::Done => warnings::Tone::Note,
        };
        let mut warnings = Warnings::default();
        warnings.add(tone, words);
        self.warning(&it.id, warnings, cx)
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
