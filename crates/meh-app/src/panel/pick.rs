use super::surface::Clicked;
use crate::{
    look::look,
    over::{Line, Sits},
    rows::Row,
    shell::Shell,
    ui,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::views::{Pick, Then};
use serde_json::Value;

impl Shell {
    pub fn render_pick(&self, its: Pick, key: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = Row::new(its.label.clone()).detail(its.detail.clone().unwrap_or_default());
        row.control(self.render_select(its, key, cx)).render(cx)
    }

    pub fn render_select(&self, its: Pick, key: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let picked = self.picked_in_view(&key);
        let is_slow = picked.is_some() && self.is_slow_in_view();
        let chosen = picked.unwrap_or(its.chosen.as_ref()).cloned();
        let words = its.says(chosen.as_ref());
        let id = SharedString::from(format!("pick-{key}"));
        let label = its.label.clone();
        let clicked = self.view_now();
        let waiting = is_slow.then(|| ui::spinner(&look(cx)));
        ui::select(id.clone(), waiting, words.clone(), &self.spots, cx)
            .aria_label(format!("{label}: {words}"))
            .when(self.waits_in_view(cx), |select| select.opacity(0.6))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if shell.waits_in_view(cx) {
                    return;
                }
                let lines = its.lines(chosen.as_ref()).into_iter().map(|line| {
                    let (key, clicked) = (key.clone(), clicked.clone());
                    let (value, then) = (line.value, line.then);
                    Line {
                        on: line.is_on,
                        icon: line.icon,
                        sits: match line.icon {
                            Some(_) => Sits::First,
                            None => Sits::default(),
                        },
                        ..Line::new(line.label, move |shell, window, cx| {
                            let (value, then) = (value.clone(), then.clone());
                            shell.picks(value, then, &key, &clicked, window, cx);
                        })
                    }
                });
                let at = shell.spots.menu(id.clone());
                shell.show_menu_of("", at, lines.collect(), window, cx);
            }))
    }

    fn picks(
        &mut self,
        value: Option<Value>,
        then: Then,
        key: &str,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.at.draws_in_an_account() {
            self.shows_as_picked(key, value, cx);
        }
        match then {
            Then::Does(action) => self.acts(action, None, clicked, window, cx),
            Then::Opens(at) => self.look_at(at, clicked, window, cx),
        }
    }
}
