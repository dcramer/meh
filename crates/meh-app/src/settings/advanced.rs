mod your_threads;

use super::size_row::{Saves, SizeRow};
use crate::{
    over::{Line, then},
    rows::{Head, Row, section},
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_client::settings::advanced::{self, Choice, Pick, Sized, agents, asks_first, storage};
use meh_link::{api::settings::Change, shared::advanced::Limit};

pub use your_threads::Unsent;

impl Shell {
    pub(super) fn render_advanced(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let now = self.hub.read(cx).index.state.advanced;
        let storage = storage(&now).map(|row| self.limit_row(row, window, cx));
        let agents = agents(&now).map(|row| self.limit_row(row, window, cx));
        let mut content = vec![Head::new("Advanced").render(), section("Storage", storage)];
        let taken = self.temporary_work_rows(cx);
        content.extend((!taken.is_empty()).then(|| section("Temporary work now", taken)));
        content.push(section("Agents", agents));
        content.push(section("Export", self.your_threads_rows(window, cx)));
        content
    }

    fn limit_row(
        &mut self,
        row: advanced::Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        match row.pick.clone() {
            Pick::Among(choices) => self.pick_row(&row, choices, cx),
            Pick::Typed(what) => self.typed_row(&row, what, window, cx),
        }
    }

    fn pick_row(
        &self,
        row: &advanced::Row,
        choices: Vec<Choice>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, name) = (row.id, row.name);
        let pick = ui::select(id, None, row.now.clone(), &self.spots, cx)
            .aria_label(format!("{name}: {}", row.now))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu(id);
                let lines = choices.iter().map(|choice| {
                    let limit = choice.limit;
                    Line {
                        on: choice.is_on,
                        ..Line::new(choice.words.clone(), move |shell, window, cx| {
                            if let Err(why) = shell.set_limit(id, limit, window, cx) {
                                shell.cant(why, cx);
                            }
                        })
                    }
                });
                shell.show_menu_of(id, at, lines.collect(), window, cx);
            }));
        Row::new(name)
            .detail(row.detail)
            .show(div().ml_auto().child(pick))
            .render(cx)
    }

    fn typed_row(
        &mut self,
        row: &advanced::Row,
        what: Sized,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = row.id;
        let row = SizeRow {
            id,
            name: row.name,
            detail: row.detail.to_owned(),
            field: what.field(),
            now: what.now(&self.hub.read(cx).index.state.advanced),
        };
        let save = move |shell: &mut Self, size, window: &mut Window, cx: &mut Context<Self>| {
            shell.set_limit(id, what.limit(size), window, cx)
        };
        self.size_row(row, save, window, cx)
    }

    fn set_limit(
        &mut self,
        id: &'static str,
        limit: Limit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Saves, String> {
        let now = self.hub.read(cx).index.state.advanced;
        let mut wanted = now;
        wanted.set(limit)?;
        if wanted == now {
            return Ok(Saves::Now);
        }
        let Some(asks) = asks_first(&now, limit) else {
            self.change(Change::Advanced { limit }, cx);
            return Ok(Saves::Now);
        };
        let save = then(move |shell, _, cx| {
            shell.change(Change::Advanced { limit }, cx);
            shell.fields.has_saved(id);
        });
        let (title, text, button) = (asks.title, asks.text, asks.button);
        self.confirm_removal(title, text, vec![], button, save, window, cx);
        Ok(Saves::OnceAgreed)
    }
}
