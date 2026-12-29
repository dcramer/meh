use super::{Choice, View};
use serde_json::{Value, json};

#[derive(Clone)]
pub struct SelectControl {
    pub label: String,
    pub choices: Vec<Choice>,
    pub chosen: Option<Value>,
    pub does: Option<String>,
    pub none: Option<String>,
    pub create: Option<Choice>,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SelectAction {
    Opens(Option<Value>),
    Does(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SelectOption {
    pub label: String,
    pub icon: Option<&'static str>,
    pub is_on: bool,
    pub value: Option<Value>,
    pub then: SelectAction,
}

impl SelectControl {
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

    pub fn says(&self, chosen: Option<&Value>) -> String {
        let all = self.create.iter().chain(&self.choices);
        let its = all.into_iter().find(|its| Some(&its.value) == chosen);
        let its = its.map(|its| its.label.clone());
        its.or_else(|| self.none.clone().filter(|_| chosen.is_none()))
            .unwrap_or_else(|| "Choose".to_owned())
    }

    pub fn lines(&self, chosen: Option<&Value>) -> Vec<SelectOption> {
        let line = |label: &str, value: Option<&Value>, then: SelectAction| SelectOption {
            label: label.to_owned(),
            icon: None,
            is_on: value == chosen,
            value: value.cloned(),
            then,
        };
        let opens = |value: &Value| SelectAction::Opens(Some(value.clone()));
        let create = self.create.iter().map(|its| SelectOption {
            icon: Some("plus"),
            ..line(&its.label, Some(&its.value), opens(&its.value))
        });
        let none = self.none.iter().map(|none| {
            let then = match &self.does {
                Some(does) => SelectAction::Does(json!({"does": does})),
                None => SelectAction::Opens(None),
            };
            line(none, None, then)
        });
        let choices = self.choices.iter().map(|its| {
            let then = match &self.does {
                Some(does) => SelectAction::Does(json!({"does": does, "about": its})),
                None => opens(&its.value),
            };
            line(&its.label, Some(&its.value), then)
        });
        create.chain(none).chain(choices).collect()
    }

    pub fn that_opens(&self, at: &Value) -> Option<Option<&Value>> {
        let is_acting = self.does.is_some();
        let choices = self.choices.iter().filter(|_| !is_acting);
        let mut all = self.create.iter().chain(choices).map(|its| &its.value);
        let is_none = at.is_null() && self.none.is_some() && !is_acting;
        all.find(|its| *its == at)
            .map(Some)
            .or(is_none.then_some(None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projects(none: Option<&str>) -> SelectControl {
        let choice = |label: &str, value: Value| Choice {
            label: label.to_owned(),
            value,
        };
        SelectControl::of(&View::Pick {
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
        let labels = |its: SelectControl| {
            let all = its.lines(None).into_iter();
            all.map(|line| (line.label, line.value.is_some())).collect()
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
        let its = SelectControl {
            create: Some(create.clone()),
            ..projects(Some("Off"))
        };
        let all = its.lines(Some(&create.value));
        let expected = SelectOption {
            label: "New project".to_owned(),
            icon: Some("plus"),
            is_on: true,
            value: Some(create.value.clone()),
            then: SelectAction::Opens(Some(create.value.clone())),
        };
        assert_eq!(all[0], expected);
        assert_eq!((&*all[1].label, all[1].is_on), ("Off", false));
        assert_eq!(its.says(Some(&create.value)), "New project");
        assert_eq!(its.says(None), "Off");
    }

    #[test]
    fn a_line_acts_or_opens_something_and_that_can_be_the_start() {
        let acts = projects(Some("Off"));
        let then = |its: &SelectControl| -> Vec<_> {
            let lines = its.lines(None).into_iter();
            lines.map(|line| line.then).collect()
        };
        let about = json!({"label": "shop", "value": {"project": "1"}});
        assert_eq!(
            then(&acts)[..2],
            [
                SelectAction::Does(json!({"does": "send"})),
                SelectAction::Does(json!({"does": "send", "about": about})),
            ]
        );
        let looks = SelectControl { does: None, ..acts };
        assert_eq!(
            then(&looks)[..2],
            [
                SelectAction::Opens(None),
                SelectAction::Opens(Some(json!({"project": "1"})))
            ],
            "none is nothing to open, not a null"
        );
        let desk = json!({"project": "2"});
        assert_eq!(looks.that_opens(&desk), Some(Some(&desk)));
        assert_eq!(looks.that_opens(&Value::Null), Some(None));
        assert_eq!(looks.that_opens(&json!({"project": "9"})), None);
        let acts = projects(Some("Off"));
        assert_eq!(acts.that_opens(&desk), None, "it acts");
        assert_eq!(acts.that_opens(&Value::Null), None, "it acts");
        let creates = SelectControl {
            create: Some(Choice {
                label: "New project".to_owned(),
                value: json!("new"),
            }),
            ..acts
        };
        assert!(creates.that_opens(&json!("new")).is_some());
    }
}
