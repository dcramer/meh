use meh_proto::ui::{Button, Does, Row, View};

pub const FOOTER_BUTTONS: usize = 3;
pub const FOOTER_BUTTONS_ON_A_PHONE: usize = 2;

#[derive(Debug, PartialEq)]
pub struct DialogView {
    pub body: Option<View>,
    pub footer: Option<Footer>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Footer {
    pub apart: Option<Button>,
    pub more: Vec<Button>,
    pub buttons: Vec<Button>,
}

impl DialogView {
    pub fn of(view: &View, most: usize) -> Self {
        let children = match view {
            View::Column { children } => children.as_slice(),
            _ => std::slice::from_ref(view),
        };
        let (body, buttons) = match children.split_last() {
            Some((View::Buttons { buttons }, body)) if fits_a_footer(buttons, most) => {
                (body, buttons.clone())
            }
            _ => (children, vec![]),
        };
        Self {
            body: match body {
                [] => None,
                [only] => Some(only.clone()),
                all => Some(View::Column {
                    children: all.to_vec(),
                }),
            },
            footer: (!buttons.is_empty()).then(|| Footer::of(buttons, most)),
        }
    }
}

fn fits_a_footer(buttons: &[Button], most: usize) -> bool {
    let has_main = buttons.iter().any(|button| button.primary);
    let has_danger = buttons.iter().any(|button| is_apart(button, buttons));
    let fits = buttons.len() - usize::from(has_danger && !has_main) <= most;
    (has_main || fits) && buttons.iter().all(|button| button.ask.is_none())
}

fn is_apart(button: &Button, all: &[Button]) -> bool {
    let has_main = all.iter().any(|button| button.primary);
    let has_danger = all.iter().any(|button| button.danger && !button.primary);
    let asks_first = has_main && !has_danger && button.confirm.is_some();
    !button.primary && (button.danger || asks_first)
}

impl Footer {
    fn of(mut buttons: Vec<Button>, most: usize) -> Self {
        let all = buttons.clone();
        let takes_back = |button: &Button| is_apart(button, &all);
        let main = buttons.iter().position(|button| button.primary);
        let main = main.map(|at| buttons.remove(at));
        let apart = buttons.iter().rposition(takes_back);
        let Some(main) = main else {
            return Self {
                apart: apart.map(|at| buttons.remove(at)),
                more: vec![],
                buttons,
            };
        };
        let beside_main = most.saturating_sub(1);
        if buttons.len() - usize::from(apart.is_some()) > beside_main {
            let (takes_back, mut shown): (Vec<_>, Vec<_>) =
                buttons.into_iter().partition(takes_back);
            let mut more = shown.split_off(beside_main.min(shown.len()));
            more.extend(takes_back);
            shown.reverse();
            shown.push(main);
            return Self {
                apart: None,
                more,
                buttons: shown,
            };
        }
        let apart = apart.map(|at| buttons.remove(at));
        buttons.reverse();
        buttons.push(main);
        Self {
            apart,
            more: vec![],
            buttons,
        }
    }
}

pub fn icon_beside_address(row: &Row, button: &Button) -> Option<&'static str> {
    if !row.mono {
        return None;
    }
    match &button.does {
        Does::Copy(text) if *text == row.title => Some("copy"),
        Does::Link(url) if *url == row.title => Some("external-link"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn button(label: &str) -> Button {
        Button::new(label, json!({"does": label}))
    }

    fn main(label: &str) -> Button {
        Button {
            primary: true,
            ..button(label)
        }
    }

    fn asks_first(label: &str) -> Button {
        Button {
            confirm: Some("Sure?".to_owned()),
            ..button(label)
        }
    }

    fn row(buttons: Vec<Button>) -> View {
        View::Buttons { buttons }
    }

    fn text() -> View {
        View::Text {
            text: "Words".to_owned(),
        }
    }

    fn labels(all: &[Button]) -> Vec<&str> {
        all.iter().map(|its| its.label.as_str()).collect()
    }

    #[test]
    fn a_few_buttons_all_fit_with_the_main_one_last() {
        let children = vec![text(), row(vec![main("Copy"), asks_first("Unpublish")])];
        let its = DialogView::of(&View::Column { children }, FOOTER_BUTTONS_ON_A_PHONE);
        assert_eq!(its.body, Some(text()));
        let footer = its.footer.unwrap();
        assert_eq!(footer.apart.unwrap().label, "Unpublish");
        assert_eq!(labels(&footer.buttons), ["Copy"]);
        assert!(footer.more.is_empty());
    }

    #[test]
    fn what_does_not_fit_beside_the_main_one_is_in_a_menu() {
        let all = vec![
            main("Copy"),
            button("Open"),
            button("Extend"),
            button("New"),
            asks_first("Unpublish"),
        ];
        let children = vec![text(), row(vec![button("Before")]), row(all)];
        let view = View::Column { children };
        let its = DialogView::of(&view, FOOTER_BUTTONS);
        let stays = vec![text(), row(vec![button("Before")])];
        assert_eq!(its.body, Some(View::Column { children: stays }));
        let footer = its.footer.unwrap();
        assert_eq!(labels(&footer.buttons), ["Extend", "Open", "Copy"]);
        assert_eq!(labels(&footer.more), ["New", "Unpublish"]);
        assert_eq!(footer.apart, None);
        let footer = DialogView::of(&view, FOOTER_BUTTONS_ON_A_PHONE).footer;
        let footer = footer.unwrap();
        assert_eq!(labels(&footer.buttons), ["Open", "Copy"]);
        assert_eq!(labels(&footer.more), ["Extend", "New", "Unpublish"]);
    }

    #[test]
    fn without_a_main_one_they_keep_their_order_and_none_is_hidden() {
        let pages = View::Column {
            children: vec![text(), row(vec![button("Previous"), asks_first("Next")])],
        };
        let footer = DialogView::of(&pages, FOOTER_BUTTONS_ON_A_PHONE).footer;
        assert_eq!(labels(&footer.unwrap().buttons), ["Previous", "Next"]);
        let choices = row(["A", "B", "C", "D"].map(button).to_vec());
        let its = DialogView::of(&choices, FOOTER_BUTTONS);
        assert_eq!((its.body, its.footer), (Some(choices), None));
    }

    #[test]
    fn what_destroys_is_apart_and_not_what_only_asks_first() {
        let danger = button("Unpublish").danger().confirm("Sure?");
        let all = vec![danger, asks_first("New link"), button("Extend")];
        let footer = DialogView::of(&row(all.clone()), FOOTER_BUTTONS_ON_A_PHONE).footer;
        let footer = footer.unwrap();
        assert_eq!(footer.apart.unwrap().label, "Unpublish");
        assert_eq!(labels(&footer.buttons), ["New link", "Extend"]);
        let with_main = [all, vec![main("Copy")]].concat();
        let footer = DialogView::of(&row(with_main), FOOTER_BUTTONS).footer;
        let footer = footer.unwrap();
        assert_eq!(footer.apart.unwrap().label, "Unpublish");
        assert_eq!(labels(&footer.buttons), ["Extend", "New link", "Copy"]);
        let alone = View::Buttons {
            buttons: vec![button("Delete").danger().primary()],
        };
        let footer = DialogView::of(&alone, FOOTER_BUTTONS).footer.unwrap();
        assert_eq!(
            (footer.apart, labels(&footer.buttons)),
            (None, vec!["Delete"])
        );
    }

    #[test]
    fn what_is_typed_in_and_what_has_words_below_stay_in_the_body() {
        let types = Button {
            ask: Some(serde_json::from_value(json!({"label": "Name"})).unwrap()),
            ..button("Save")
        };
        for children in [
            vec![text(), row(vec![types])],
            vec![row(vec![button("Go")]), text()],
        ] {
            let view = View::Column { children };
            let its = DialogView::of(&view, FOOTER_BUTTONS);
            assert_eq!((its.body, its.footer), (Some(view), None));
        }
    }

    #[test]
    fn only_a_button_for_the_address_itself_is_an_icon() {
        let url = "https://example.com/a";
        let row = Row {
            title: url.to_owned(),
            mono: true,
            ..Row::default()
        };
        assert_eq!(
            icon_beside_address(&row, &Button::link("Open", url.to_owned())),
            Some("external-link")
        );
        let other = Button::link("Docs", "https://example.com/b".to_owned());
        assert_eq!(icon_beside_address(&row, &other), None);
        assert_eq!(icon_beside_address(&row, &button("Extend")), None);
    }
}
