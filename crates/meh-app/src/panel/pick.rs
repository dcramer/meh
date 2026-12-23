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
use meh_proto::ui::{Choice, View};
use serde_json::{Value, json};

#[derive(Clone)]
pub struct Pick {
    pub label: String,
    pub choices: Vec<Choice>,
    pub chosen: Option<Value>,
    pub does: Option<String>,
    pub none: Option<String>,
    pub create: Option<Choice>,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Picks {
    Create(Choice),
    Nothing,
    One(Choice),
}

impl Picks {
    fn value(&self) -> Option<&Value> {
        match self {
            Self::Create(its) | Self::One(its) => Some(&its.value),
            Self::Nothing => None,
        }
    }
}

impl Pick {
    pub fn of(view: &View) -> Option<Self> {
        let View::Pick {
            label,
            choices,
            chosen,
            does,
            none,
            create,
            detail,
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
            create: create.clone(),
            detail: detail.clone(),
        })
    }

    fn says(&self, chosen: Option<&Value>) -> String {
        let all = self.create.iter().chain(&self.choices);
        let its = all.into_iter().find(|its| Some(&its.value) == chosen);
        let its = its.map(|its| its.label.clone());
        its.or_else(|| self.none.clone().filter(|_| chosen.is_none()))
            .unwrap_or_else(|| "Choose".to_owned())
    }

    fn all(&self) -> Vec<(String, Picks)> {
        let one =
            |its: &Choice, picks: fn(Choice) -> Picks| (its.label.clone(), picks(its.clone()));
        let create = self.create.iter().map(|its| one(its, Picks::Create));
        let none = self.none.iter().map(|none| (none.clone(), Picks::Nothing));
        let choices = self.choices.iter().map(|its| one(its, Picks::One));
        create.chain(none).chain(choices).collect()
    }
}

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
                let lines = its.all().into_iter().map(|(label, picks)| {
                    let (does, key, clicked) = (its.does.clone(), key.clone(), clicked.clone());
                    let (icon, sits) = match picks {
                        Picks::Create(_) => (Some("plus"), Sits::First),
                        Picks::Nothing | Picks::One(_) => (None, Sits::default()),
                    };
                    Line {
                        on: picks.value() == chosen.as_ref(),
                        icon,
                        sits,
                        ..Line::new(label, move |shell, window, cx| {
                            let does = does.clone();
                            shell.picks(does, picks.clone(), &key, &clicked, window, cx);
                        })
                    }
                });
                let at = shell.spots.menu(id.clone());
                shell.show_menu_of("", at, lines.collect(), window, cx);
            }))
    }

    fn picks(
        &mut self,
        does: Option<String>,
        picks: Picks,
        key: &str,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = picks.value().cloned();
        if self.at.draws_in_an_account() {
            self.shows_as_picked(key, value.clone(), cx);
        }
        match (does, picks) {
            (Some(does), Picks::Nothing) => {
                self.acts(json!({"does": does}), None, clicked, window, cx);
            }
            (Some(does), Picks::One(choice)) => {
                self.acts(
                    json!({"does": does, "about": choice}),
                    None,
                    clicked,
                    window,
                    cx,
                );
            }
            (_, Picks::Create(_)) | (None, _) => self.look_at(value, clicked, window, cx),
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
            create: None,
            detail: None,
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
            all.map(|(label, its)| (label, its.value().is_some()))
                .collect()
        };
        let all: Vec<_> = labels(projects(Some("Off")));
        let (off, shop, desk) = ("Off".to_owned(), "shop".to_owned(), "desk".to_owned());
        assert_eq!(
            all,
            [(off, false), (shop.clone(), true), (desk.clone(), true)]
        );
        assert_eq!(labels(projects(None)), [(shop, true), (desk, true)]);
    }

    #[test]
    fn a_new_one_comes_before_all_and_can_be_whats_chosen() {
        let create = Choice {
            label: "New project".to_owned(),
            value: json!({"creates_in": "acme"}),
        };
        let its = Pick {
            create: Some(create.clone()),
            ..projects(Some("Off"))
        };
        let all = its.all();
        assert_eq!(all[0], ("New project".to_owned(), Picks::Create(create)));
        assert_eq!(all[1], ("Off".to_owned(), Picks::Nothing));
        assert_eq!(
            its.says(Some(&json!({"creates_in": "acme"}))),
            "New project"
        );
        assert_eq!(its.says(None), "Off");
    }
}
