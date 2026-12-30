mod export;

use super::Fields;
use crate::{
    app_state::Status,
    overlays::{Line, then},
    rows::{Head, Row, section},
    shell::Shell,
    ui, ui_inspector,
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::settings::advanced::{
    Pick, Row as Limited, Sized, asks_to_go, change, expires_sooner, sections,
};
use meh_link::shared::limits::LimitChange;

pub use export::Unsent;

const FIELD: Pixels = px(150.);

pub struct Typing {
    row: &'static str,
    field: Entity<InputState>,
    refused: Option<String>,
    _hears: Subscription,
}

impl Shell {
    pub(super) fn render_advanced(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let now = self.hub.read(cx).index.state.advanced;
        let mut content = vec![Head::new("Advanced").render()];
        content.extend(sections(&now).into_iter().map(|its| {
            let rows = its.rows.into_iter().map(|row| self.limit_row(row, cx));
            section(its.name, rows.collect::<Vec<_>>())
        }));
        content.push(section("Export", self.your_threads_rows(window, cx)));
        content
    }

    fn limit_row(&self, row: Limited, cx: &mut Context<Self>) -> Stateful<Div> {
        if let LimitChange::Spaces(on) = row.limit {
            let switch = ui::switch(row.id, row.name, on, cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    if let Err(why) = shell.set_limit(LimitChange::Spaces(!on), window, cx) {
                        shell.cant(why, cx);
                    }
                },
            ));
            return Row::new(row.name)
                .detail(row.detail)
                .control(switch)
                .render(cx);
        }
        if let LimitChange::Automations(on) = row.limit {
            let switch = ui::switch(row.id, row.name, on, cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    if let Err(why) = shell.set_limit(LimitChange::Automations(!on), window, cx) {
                        shell.cant(why, cx);
                    }
                },
            ));
            return Row::new(row.name)
                .detail(row.detail)
                .control(switch)
                .render(cx);
        }
        let typing = self.fields.typing.as_ref().filter(|its| its.row == row.id);
        if let Some(typing) = typing {
            let field = ui::input(&typing.field).aria_label(row.name);
            let refused = typing.refused.clone();
            return Row::new(row.name)
                .refused(refused.is_some())
                .detail(refused.unwrap_or_else(|| row.detail.to_owned()))
                .show(ui_inspector::field(row.name, field).w(FIELD).ml_auto())
                .render(cx);
        }
        let (id, name, choices) = (row.id, row.name, row.choices);
        let pick = ui::select(id, None, row.now.clone(), &self.spots, cx)
            .aria_label(format!("{name}: {}", row.now))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu(id);
                let lines = choices.iter().map(|choice| {
                    let pick = choice.pick;
                    Line {
                        on: choice.is_on,
                        ..Line::new(choice.words.clone(), move |shell, window, cx| match pick {
                            Pick::Set(limit) => {
                                if let Err(why) = shell.set_limit(limit, window, cx) {
                                    shell.cant(why, cx);
                                }
                            }
                            Pick::Custom(what) => shell.types_a_size(id, what, window, cx),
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

    fn types_a_size(
        &mut self,
        row: &'static str,
        what: Sized,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fields.counting = None;
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(what.placeholder()));
        field.update(cx, |field, cx| field.focus(window, cx));
        let hears = cx.subscribe_in(&field, window, move |shell, field, event, window, cx| {
            if let (InputEvent::Change, Some(typing)) = (event, &mut shell.fields.typing) {
                typing.refused = None;
                cx.notify();
            }
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                let typed = field.read(cx).value().trim().to_owned();
                let is_left = matches!(event, InputEvent::Blur);
                shell.typed_a_size(what, &typed, is_left, window, cx);
            }
        });
        self.fields.typing = Some(Typing {
            row,
            field,
            refused: None,
            _hears: hears,
        });
        cx.notify();
    }

    fn typed_a_size(
        &mut self,
        what: Sized,
        typed: &str,
        is_left: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(typing) = self.fields.typing.take() else {
            return;
        };
        cx.notify();
        if typed.is_empty() || (is_left && typing.refused.is_some()) {
            return;
        }
        let limit = what.read(typed);
        if let Err(why) = limit.and_then(|limit| self.set_limit(limit, window, cx)) {
            let refused = Some(why);
            self.fields.typing = Some(Typing { refused, ..typing });
        }
    }

    fn set_limit(
        &mut self,
        limit: LimitChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.fields.counting = None;
        let now = self.hub.read(cx).index.state.advanced;
        let mut wanted = now;
        wanted.set(limit)?;
        if wanted == now {
            return Ok(());
        }
        let change = change(&now, limit);
        let Some(counts) = expires_sooner(&now, limit) else {
            self.change(change, cx);
            return Ok(());
        };
        let hub = self.hub.read(cx);
        let link = hub.link.clone().filter(|_| hub.status == Status::Online);
        self.fields.counting = Some(cx.spawn_in(window, async move |shell, cx| {
            let counted = match link {
                Some(link) => link.ask(counts).await.ok(),
                None => None,
            };
            let threads = counted.map(|its| its.threads);
            let _ = shell.update_in(cx, |shell, window, cx| {
                let Some(asks) = asks_to_go(limit, threads) else {
                    return shell.change(change, cx);
                };
                let save = then(move |shell, _, cx| shell.change(change.clone(), cx));
                let (title, text, button) = (asks.title, asks.text, asks.button);
                shell.confirm_removal(title, text, vec![], &button, save, window, cx);
            });
        }));
        Ok(())
    }
}

impl Fields {
    pub fn stops_typing(&mut self) -> bool {
        self.typing.take().is_some()
    }
}
