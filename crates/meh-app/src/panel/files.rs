use super::AROUND;
use crate::{
    look::look,
    shell::Shell,
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::{
    files::{self, Linked},
    tabs::Key,
};
use meh_proto::ui::View;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

const MOST_AT_ONCE: usize = 8;
const MOST: usize = 32;
const CANT_SHOW: &str = "Can't show this one here.";
const TOO_MANY: &str = "Too many to show at once.";

type Picture = Result<Arc<Image>, String>;
pub(super) type InView = BTreeMap<String, Picture>;

#[derive(Debug, Default, PartialEq, Eq)]
struct ToBring {
    pictures: VecDeque<String>,
    others: Vec<(String, &'static str)>,
}

fn shown_in(view: &View) -> Vec<&str> {
    match view {
        View::Column { children } => children.iter().flat_map(shown_in).collect(),
        View::File { path } => vec![path],
        _ => vec![],
    }
}

fn to_bring(view: &View) -> ToBring {
    let mut all = ToBring::default();
    for path in shown_in(view) {
        let is_known = all.pictures.iter().any(|its| its == path)
            || all.others.iter().any(|(its, _)| its == path);
        let path = path.to_owned();
        match files::picture(&path) {
            _ if is_known => {}
            None => all.others.push((path, CANT_SHOW)),
            Some(_) if all.pictures.len() < MOST => all.pictures.push_back(path),
            Some(_) => all.others.push((path, TOO_MANY)),
        }
    }
    all
}

fn the_one_that_saves(view: &View) -> Option<&str> {
    let mut all = view.files();
    all.dedup();
    match all[..] {
        [path] => Some(path),
        _ => None,
    }
}

fn cant_show(view: &mut InView, path: String, why: String) {
    if !view.get(&path).is_some_and(Result::is_ok) {
        view.insert(path, Err(why));
    }
}

impl Shell {
    fn bring_picture(
        &self,
        linked: Linked,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Picture, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(link) = self.link(cx) else { return };
        let asked = link
            .clone()
            .run(async move { files::whole(&link, linked).await });
        self.ask_either(asked, window, cx, move |shell, picture, window, cx| {
            let picture = picture.and_then(|(_, bytes)| {
                let format = image_format(&bytes).ok_or("that isn't a picture")?;
                Ok(Arc::new(Image::from_bytes(format, bytes)))
            });
            then(shell, picture, window, cx);
        });
    }

    pub(super) fn follow_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ToBring { pictures, others } = self.side.view().map(to_bring).unwrap_or_default();
        self.side.files.retain(|path, _| pictures.contains(path));
        for (path, why) in others {
            self.side.files.insert(path, Err(why.to_owned()));
        }
        self.side.files_to_come = pictures;
        for _ in 0..MOST_AT_ONCE {
            self.bring_the_next(window, cx);
        }
    }

    fn bring_the_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(thread), Some(shown)) = (self.side.thread, &self.side.view) else {
            return;
        };
        let shown = Arc::downgrade(shown);
        let Some(path) = self.side.files_to_come.pop_front() else {
            return;
        };
        let linked = Linked {
            thread,
            path: path.clone(),
        };
        self.bring_picture(linked, window, cx, move |shell, picture, window, cx| {
            let now = shell.side.view.as_ref().map(Arc::downgrade);
            if !now.is_some_and(|now| now.ptr_eq(&shown)) {
                return;
            }
            match picture {
                Ok(picture) => drop(shell.side.files.insert(path, Ok(picture))),
                Err(why) => cant_show(&mut shell.side.files, path, sentence(&why)),
            }
            shell.bring_the_next(window, cx);
        });
    }

    pub(super) fn fill_picture(
        &mut self,
        linked: Linked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, thread) = (Key::Picture(linked.path.clone()), linked.thread);
        self.bring_picture(linked, window, cx, move |shell, picture, _, _| {
            if shell.side.thread != Some(thread) {
                return;
            }
            match picture {
                Ok(picture) => drop(shell.side.pictures.insert(key, picture)),
                Err(why) if shell.side.tabs.at == Some(key) => {
                    shell.side.trouble = Some(sentence(&why));
                }
                Err(_) => {}
            }
        });
    }

    pub(super) fn render_picture(&self, key: &Key, cx: &App) -> AnyElement {
        let picture = self.side.pictures.get(key);
        picture.map_or_else(|| div().into_any_element(), |its| in_the_middle(its, cx))
    }

    pub(super) fn render_file_alone(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        match self.side.files.get(path) {
            Some(Ok(picture)) => in_the_middle(picture, cx),
            Some(Err(_)) => div()
                .px(px(AROUND))
                .child(self.render_file(path, cx))
                .into_any_element(),
            None => div().into_any_element(),
        }
    }

    pub(super) fn render_file(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        match self.side.files.get(path) {
            Some(Ok(picture)) => img(picture.clone())
                .max_w_full()
                .object_fit(ObjectFit::ScaleDown)
                .into_any_element(),
            Some(Err(why)) => super::view::nothing(path, why, cx).into_any_element(),
            None => div().into_any_element(),
        }
    }

    pub(super) fn file_on_screen(&self, cx: &App) -> Option<Linked> {
        let thread = self
            .side
            .thread
            .filter(|_| self.side_trouble(cx).is_none())?;
        let path = match &self.side.tabs.at {
            Some(Key::Picture(path)) => path,
            Some(Key::Tool(_)) => the_one_that_saves(self.side.view()?)?,
            _ => return None,
        };
        let path = path.to_owned();
        Some(Linked { thread, path })
    }

    pub(super) fn render_save(&self, linked: Linked, cx: &mut Context<Self>) -> AnyElement {
        let name = format!("Save {}", linked.name());
        ui::icon_button("save-file", "download", name, &self.holes, cx)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.save_file(linked.clone(), window, cx);
            }))
            .into_any_element()
    }
}

fn in_the_middle(picture: &Arc<Image>, cx: &App) -> AnyElement {
    let picture = img(picture.clone())
        .max_w_full()
        .max_h_full()
        .object_fit(ObjectFit::ScaleDown);
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(AROUND))
        .bg(look(cx).ink)
        .child(picture)
        .into_any_element()
}

pub(crate) fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::Webp),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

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
        let below = |more| column([vec![View::nothing("Output", "")], more].concat());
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

    #[test]
    fn a_picture_stays_when_its_next_one_doesnt_come() {
        let mut view = InView::new();
        cant_show(&mut view, "a.png".to_owned(), "No answer.".to_owned());
        assert!(view["a.png"].is_err());
        let picture = Image::from_bytes(ImageFormat::Png, vec![]);
        view.insert("a.png".to_owned(), Ok(Arc::new(picture)));
        cant_show(&mut view, "a.png".to_owned(), "No answer.".to_owned());
        assert!(view["a.png"].is_ok());
    }
}
