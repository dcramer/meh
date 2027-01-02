use crate::attachments::picture;
use meh_proto::ui::View;
use std::collections::VecDeque;

pub const MOST: usize = 32;
pub const CANT_SHOW: &str = "Can't preview this file here.";
pub const TOO_MANY: &str = "Too many to show at once.";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ToBring {
    pub pictures: VecDeque<String>,
    pub others: Vec<(String, &'static str)>,
}

fn shown_in(view: &View) -> Vec<&str> {
    match view {
        View::Column { children } => children.iter().flat_map(shown_in).collect(),
        View::File { path } => vec![path],
        _ => vec![],
    }
}

pub fn to_bring(view: &View) -> ToBring {
    let mut all = ToBring::default();
    for path in shown_in(view) {
        let is_known = all.pictures.iter().any(|its| its == path)
            || all.others.iter().any(|(its, _)| its == path);
        let path = path.to_owned();
        match picture(&path) {
            _ if is_known => {}
            None => all.others.push((path, CANT_SHOW)),
            Some(_) if all.pictures.len() < MOST => all.pictures.push_back(path),
            Some(_) => all.others.push((path, TOO_MANY)),
        }
    }
    all
}

pub fn the_one_that_saves(view: &View) -> Option<&str> {
    let mut all = view.files();
    all.dedup();
    match all[..] {
        [path] => Some(path),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> View {
        let path = path.to_owned();
        View::File { path }
    }

    fn code(saves: bool) -> View {
        View::Code {
            path: "a.rs".to_owned(),
            text: String::new(),
            line: None,
            saves,
        }
    }

    fn column(children: Vec<View>) -> View {
        View::Column { children }
    }

    #[test]
    fn a_file_can_be_saved_wherever_it_is_if_its_the_only_one() {
        assert_eq!(the_one_that_saves(&file("a.png")), Some("a.png"));
        assert_eq!(the_one_that_saves(&code(true)), Some("a.rs"));
        assert_eq!(the_one_that_saves(&code(false)), None);
        let below = |more| column([vec![View::nothing("Output")], more].concat());
        let one = below(vec![column(vec![file("a.png")])]);
        assert_eq!(the_one_that_saves(&one), Some("a.png"));
        assert_eq!(the_one_that_saves(&below(vec![code(true)])), Some("a.rs"));
        let two = below(vec![file("a.png"), code(true)]);
        assert_eq!(the_one_that_saves(&two), None);
    }

    #[test]
    fn each_picture_comes_once_in_order_and_whats_left_out_says_why() {
        let all = (0..MOST + 2).map(|at| file(&format!("{at}.png")));
        let twice = all.chain([file("0.png"), file("data.bin"), code(true)]);
        let ToBring { pictures, others } = to_bring(&column(twice.collect()));
        let first = (0..MOST).map(|at| format!("{at}.png"));
        assert_eq!(pictures, first.collect::<VecDeque<_>>());
        let others: Vec<_> = others.iter().map(|(path, why)| (&**path, *why)).collect();
        let last = [format!("{MOST}.png"), format!("{}.png", MOST + 1)];
        let expected = [
            (&*last[0], TOO_MANY),
            (&*last[1], TOO_MANY),
            ("data.bin", CANT_SHOW),
        ];
        assert_eq!(others, expected);
    }
}
