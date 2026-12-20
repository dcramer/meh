use crate::{
    look::look,
    over::Line,
    rows::Row,
    shell::{At, Shell},
    ui,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_proto::ui::{Choice, View};
use serde_json::{Value, json};

#[derive(Clone)]
pub struct Pick {
    pub label: String,
    pub choices: Vec<Choice>,
    pub chosen: Option<Value>,
    pub does: Option<String>,
    pub none: Option<String>,
}

impl Pick {
    pub fn of(view: &View) -> Option<Self> {
        let View::Pick {
            label,
            choices,
            chosen,
            does,
            none,
        } = view
        else {
            return None;
        };
        Some(Self {
            label: label.clone(),
            choices: choices.clone(),
            chosen: chosen.clone(),
            does: does.clone(),
            none: none.clone(),
        })
    }

    fn says(&self, chosen: Option<&Value>) -> String {
        let its = self.choices.iter().find(|its| Some(&its.value) == chosen);
        let its = its.map(|its| its.label.clone());
        its.or_else(|| self.none.clone().filter(|_| chosen.is_none()))
            .unwrap_or_else(|| "Choose".to_owned())
    }

    fn all(&self) -> Vec<(String, Option<Choice>)> {
        let none = self.none.clone().map(|none| (none, None));
        let choices = self.choices.iter().cloned();
        let choices = choices.map(|its| (its.label.clone(), Some(its)));
        none.into_iter().chain(choices).collect()
    }
}

impl Shell {
    pub fn render_pick(&self, its: Pick, key: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let picked = self.picked_in_view(&key);
        let is_slow = picked.is_some() && self.is_slow_in_view();
        let chosen = picked.unwrap_or(its.chosen.as_ref()).cloned();
        let words = its.says(chosen.as_ref());
        let id = SharedString::from(format!("pick-{key}"));
        let label = its.label.clone();
        let waiting =
            is_slow.then(|| ui::spinner(SharedString::from(format!("{id}-waits")), &look(cx)));
        let select = ui::select(id.clone(), waiting, words.clone(), &self.spots, cx)
            .aria_label(format!("{label}: {words}"))
            .when(self.waits_in_view(), |select| select.opacity(0.6))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if shell.waits_in_view() {
                    return;
                }
                let lines = its.all().into_iter().map(|(label, choice)| {
                    let value = choice.as_ref().map(|its| its.value.clone());
                    let (does, key) = (its.does.clone(), key.clone());
                    Line {
                        on: value == chosen,
                        ..Line::new(label, move |shell, window, cx| {
                            shell.picks(does.clone(), choice.clone(), &key, window, cx);
                        })
                    }
                });
                let at = shell.spots.menu(id.clone());
                shell.show_menu_of("", at, lines.collect(), window, cx);
            }));
        Row::new(label).control(select).render(cx)
    }

    fn picks(
        &mut self,
        does: Option<String>,
        choice: Option<Choice>,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = choice.as_ref().map(|its| its.value.clone());
        if matches!(self.at, At::ExtensionSettings(_)) {
            self.shows_as_picked(key, value.clone(), cx);
        }
        match (does, choice) {
            (Some(does), None) => self.acts(json!({"does": does}), window, cx),
            (Some(does), choice) => {
                self.acts(json!({"does": does, "about": choice}), window, cx);
            }
            (None, _) => self.look_at(value, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn projects(none: Option<&str>) -> Pick {
        let choice = |label: &str, value: Value| Choice {
            label: label.to_owned(),
            value,
        };
        Pick::of(&View::Pick {
            label: "Send your threads to".to_owned(),
            choices: vec![
                choice("shop", json!({"project": "1"})),
                choice("desk", json!({"project": "2"})),
            ],
            chosen: None,
            does: Some("send".to_owned()),
            none: none.map(str::to_owned),
        })
        .unwrap()
    }

    #[test]
    fn it_says_whats_chosen_and_asks_only_if_nothing_can_be() {
        let its = projects(Some("Off"));
        assert_eq!(its.says(Some(&json!({"project": "2"}))), "desk");
        assert_eq!(its.says(None), "Off");
        assert_eq!(its.says(Some(&json!({"project": "9"}))), "Choose");
        assert_eq!(projects(None).says(None), "Choose");
        assert_eq!(its.says(Some(&Value::Null)), "Choose", "null is a value");
    }

    #[test]
    fn choosing_none_comes_first_so_its_never_out_of_sight() {
        let labels = |its: Pick| {
            let all = its.all().into_iter();
            all.map(|(label, its)| (label, its.is_some())).collect()
        };
        let all: Vec<_> = labels(projects(Some("Off")));
        let (off, shop, desk) = ("Off".to_owned(), "shop".to_owned(), "desk".to_owned());
        assert_eq!(
            all,
            [(off, false), (shop.clone(), true), (desk.clone(), true)]
        );
        assert_eq!(labels(projects(None)), [(shop, true), (desk, true)]);
    }
}
