use super::AROUND;
use crate::{
    look::look,
    shell::Shell,
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::{
    files::{
        self, Linked,
        in_view::{ToBring, the_one_that_saves, to_bring},
    },
    tabs::Key,
};
use std::{collections::BTreeMap, sync::Arc};

const MOST_AT_ONCE: usize = 8;

type Picture = Result<Arc<Image>, String>;
pub(super) type InView = BTreeMap<String, Picture>;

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
                Ok(picture) => {
                    if shell.side.tabs.at.as_ref() == Some(&key) {
                        shell.side.trouble = None;
                    }
                    shell.side.pictures.insert(key, picture);
                }
                Err(why) if shell.is_missing(&key) => {
                    shell.side.trouble = Some(sentence(&why));
                }
                Err(_) => {}
            }
        });
    }

    fn is_missing(&self, picture: &Key) -> bool {
        self.side.tabs.at.as_ref() == Some(picture) && !self.side.pictures.contains_key(picture)
    }

    pub fn show_picture_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let threads = &self.hub.read(cx).index.threads;
        let is_there = self
            .side
            .thread
            .is_some_and(|its| threads.contains_key(&its));
        let is_a_picture = matches!(self.side.tabs.at, Some(Key::Picture(_)));
        if is_there && is_a_picture {
            self.fill_tab(window, cx);
        }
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
