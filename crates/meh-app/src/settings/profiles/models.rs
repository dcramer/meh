use crate::{
    shell::{At, Shell},
    theme::look,
    ui::{
        self,
        rows::{Head, Row, group},
    },
    ui_inspector::off,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    now_ms,
    provider_keys::{self, FamilyRow, ModelRow, Ticked, WHAT_MODELS_ARE_FOR, waits_for_models},
};
use meh_link::api::settings::Change;
use meh_proto::id::KeyId;
use std::collections::BTreeSet;

pub const SEARCH: &str = "models of a key";
const INSIDE: Pixels = px(48.);

#[derive(Default)]
pub struct Unfolded {
    turned: BTreeSet<String>,
    older: BTreeSet<String>,
}

fn flip(all: &mut BTreeSet<String>, name: String) {
    if !all.remove(&name) {
        all.insert(name);
    }
}

impl Shell {
    pub fn render_models_page(
        &mut self,
        key: KeyId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let state = &hub.index.state;
        let Some((id, profile)) = state.paid_with(key).next() else {
            return vec![];
        };
        let (id, name) = (*id, profile.name.clone());
        let on = provider_keys::how_many_on(state, key);
        let listed = self.models_of(key);
        let count = listed
            .here()
            .map_or(0, |its| its.families.iter().map(|f| f.models.len()).sum());
        let search = self.search_for(SEARCH, format!("Search {count} models"), count, window, cx);
        let shell = cx.weak_entity();
        let head = Head::new("Models")
            .below(self.at, &shell, cx)
            .within(&name, At::Profile(id), &shell, cx)
            .about(ui::quiet(WHAT_MODELS_ARE_FOR, cx))
            .action(ui::quiet(on, cx));
        let mut content = vec![head.render()];
        content.extend(search.field);
        content.push(self.render_models_of(key, &search.typed, cx));
        content
    }

    pub fn render_models_of(&self, key: KeyId, typed: &str, cx: &mut Context<Self>) -> AnyElement {
        let (hub, listed) = (self.hub.read(cx), self.models_of(key));
        if let Some((why, is_coming)) = waits_for_models(&hub.index.state, key, &listed) {
            return match is_coming {
                true => ui::busy(why, cx),
                false => ui::quiet(why, cx).into_any_element(),
            };
        }
        let listed = listed.here().cloned().unwrap_or_default();
        let models = provider_keys::models(&hub.index.state, key, &listed, now_ms());
        if !typed.is_empty() {
            let found = models.found(typed).into_iter();
            let rows: Vec<_> = found
                .map(|its| self.model_row(key, its, false, cx))
                .collect();
            return match rows.is_empty() {
                true => ui::nothing_found(cx),
                false => group(rows),
            };
        }
        let mut rows = vec![];
        for family in &models.families {
            let is_turned = self.fields.models.turned.contains(&family.name);
            let is_open = is_turned != models.open_at_once;
            rows.push(self.family_row(key, family, is_open, cx));
            if !is_open {
                continue;
            }
            let front = family.front.iter();
            rows.extend(front.map(|its| self.model_row(key, its, true, cx)));
            if family.older.is_empty() {
                continue;
            }
            let shows_older = self.fields.models.older.contains(&family.name);
            rows.push(self.older_row(family, shows_older, cx));
            let older = family.older.iter().filter(|_| shows_older);
            rows.extend(older.map(|its| self.model_row(key, its, true, cx)));
        }
        group(rows)
    }

    fn family_row(
        &self,
        key: KeyId,
        family: &FamilyRow,
        is_open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tick = match family.ticked {
            Ticked::None => ui::Tick::Off,
            Ticked::Some => ui::Tick::Some,
            Ticked::All => ui::Tick::On,
        };
        let (models, on) = family.turns.clone();
        let id = SharedString::from(format!("all-{}", family.name));
        let label = format!("All {} models", family.name);
        let can_turn = !models.is_empty();
        let tick = ui::checkbox_of(id, label, tick, cx)
            .children(off(!can_turn))
            .when(!can_turn, |tick| tick.opacity(0.4))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                if models.is_empty() {
                    return;
                }
                let models = models.clone();
                shell.change(Change::KeyModels { key, models, on }, cx);
            }));
        let name = family.name.clone();
        let unfold = cx.listener(move |shell: &mut Self, _: &ClickEvent, _, cx| {
            flip(&mut shell.fields.models.turned, name.clone());
            cx.notify();
        });
        Row::new(family.name.clone())
            .lead(tick)
            .state(family.says.clone(), cx)
            .unfolds(
                SharedString::from(format!("family-{}", family.name)),
                is_open,
                unfold,
            )
            .render(cx)
    }

    fn older_row(
        &self,
        family: &FamilyRow,
        is_open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = family.name.clone();
        let unfold = cx.listener(move |shell: &mut Self, _: &ClickEvent, _, cx| {
            flip(&mut shell.fields.models.older, name.clone());
            cx.notify();
        });
        Row::new("Older and other")
            .state(family.older.len().to_string(), cx)
            .unfolds(
                SharedString::from(format!("older-{}", family.name)),
                is_open,
                unfold,
            )
            .render(cx)
            .pl(INSIDE)
    }

    fn model_row(
        &self,
        key: KeyId,
        its: &ModelRow,
        is_inside: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (model, on) = (its.id.clone(), its.is_on);
        let id = SharedString::from(format!("model-{model}"));
        let can_turn = its.can_turn;
        let tick = ui::checkbox(id.clone(), its.name.clone(), on, cx).children(off(!can_turn));
        let turn = cx.listener(move |shell: &mut Self, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            if !can_turn {
                return;
            }
            let models = [model.clone()].into();
            shell.change(
                Change::KeyModels {
                    key,
                    models,
                    on: !on,
                },
                cx,
            );
        });
        let raised = look(cx).raise_2;
        let row = Row::new(its.name.clone())
            .lead(tick)
            .state(its.says.clone(), cx)
            .on_one_line()
            .id(SharedString::from(format!("row-of-{id}")))
            .render(cx)
            .when(!can_turn, |row| row.opacity(0.4))
            .when(can_turn, |row| {
                row.cursor_pointer().hover(move |style| style.bg(raised))
            })
            .on_click(turn);
        match is_inside {
            true => row.pl(INSIDE),
            false => row,
        }
    }
}
