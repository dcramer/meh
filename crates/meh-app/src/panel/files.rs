use super::{AROUND, code::CANT_SHOW};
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
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const MOST_AT_ONCE: usize = 8;

type Picture = Result<Arc<Image>, String>;
pub(super) type InView = BTreeMap<String, Picture>;

fn files_in(view: &View) -> BTreeSet<String> {
    match view {
        View::File { path } => BTreeSet::from([path.clone()]),
        View::Column { children } => {
            let all = children.iter().flat_map(files_in);
            all.take(MOST_AT_ONCE).collect()
        }
        _ => BTreeSet::new(),
    }
}

fn that_saves(view: &View) -> Option<&str> {
    match view {
        View::File { path }
        | View::Code {
            path, saves: true, ..
        } => Some(path),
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
        then: impl FnOnce(&mut Self, Picture) + 'static,
    ) {
        let Some(link) = self.link(cx) else { return };
        let asked = link
            .clone()
            .run(async move { files::whole(&link, linked).await });
        self.ask_either(asked, window, cx, move |shell, picture, _, _| {
            let picture = picture.and_then(|(_, bytes)| {
                let format = image_format(&bytes).ok_or("that isn't a picture")?;
                Ok(Arc::new(Image::from_bytes(format, bytes)))
            });
            then(shell, picture);
        });
    }

    pub(super) fn follow_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.side.view().map(files_in).unwrap_or_default();
        self.side.files.retain(|path, _| paths.contains(path));
        let (Some(thread), Some(shown)) = (self.side.thread, self.side.view.clone()) else {
            return;
        };
        for path in paths {
            if files::picture(&path).is_none() {
                cant_show(&mut self.side.files, path, CANT_SHOW.to_owned());
                continue;
            }
            let shown = Arc::downgrade(&shown);
            let linked = Linked {
                thread,
                path: path.clone(),
            };
            self.bring_picture(linked, window, cx, move |shell, picture| {
                let now = shell.side.view.as_ref().map(Arc::downgrade);
                if !now.is_some_and(|now| now.ptr_eq(&shown)) {
                    return;
                }
                match picture {
                    Ok(picture) => drop(shell.side.files.insert(path, Ok(picture))),
                    Err(why) => cant_show(&mut shell.side.files, path, sentence(&why)),
                }
            });
        }
    }

    pub(super) fn fill_picture(
        &mut self,
        linked: Linked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, thread) = (Key::Picture(linked.path.clone()), linked.thread);
        self.bring_picture(linked, window, cx, move |shell, picture| {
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

    pub(super) fn file_on_screen(&self) -> Option<Linked> {
        let thread = self.side.thread.filter(|_| self.side.trouble.is_none())?;
        let path = match &self.side.tabs.at {
            Some(Key::Picture(path)) => path,
            Some(Key::Tool(_)) => that_saves(self.side.view()?)?,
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

    #[test]
    fn a_file_can_be_saved_and_code_only_if_its_one() {
        assert_eq!(that_saves(&file("a.png")), Some("a.png"));
        assert_eq!(that_saves(&code(true)), Some("a.rs"));
        assert_eq!(that_saves(&code(false)), None);
    }

    #[test]
    fn no_more_files_are_asked_for_than_one_screen_shows() {
        let children = (0..40).map(|at| file(&format!("{at}.png"))).collect();
        assert_eq!(files_in(&View::Column { children }).len(), MOST_AT_ONCE);
        assert!(files_in(&code(true)).is_empty());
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
