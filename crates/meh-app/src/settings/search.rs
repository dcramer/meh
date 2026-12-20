use crate::{names, shell::Shell, ui};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{
    find::is_many,
    pleasantries::{Moment, say},
    sidebar::Page,
};
use meh_link::find::score;
use std::collections::BTreeMap;

pub type Searches = BTreeMap<&'static str, Entity<InputState>>;

#[derive(Default)]
pub struct Search {
    pub field: Option<AnyElement>,
    pub typed: String,
}

impl Search {
    pub fn is_on(&self) -> bool {
        !self.typed.is_empty()
    }

    pub fn finds(&self, name: &str, also: &[Option<&str>]) -> bool {
        let also: Vec<_> = also.iter().copied().flatten().collect();
        score(&self.typed, name, &also.join(" ")).is_some()
    }

    pub fn nothing(cx: &App) -> AnyElement {
        let words = say(Moment::NothingFound, meh_client::now_ms());
        ui::quiet(words, cx)
            .text_size(ui::CONTROL)
            .into_any_element()
    }
}

impl Shell {
    pub fn search_page(
        &mut self,
        page: Page,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Search {
        let words = format!("Search {}", page.name().to_lowercase());
        self.search_for(page.name(), words, count, window, cx)
    }

    pub fn search_for(
        &mut self,
        what: &'static str,
        words: impl Into<SharedString>,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Search {
        if !is_many(count) {
            return Search::default();
        }
        let words = words.into();
        let searches = &mut self.fields.searches;
        let field = searches.entry(what).or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(words.clone()));
            cx.subscribe(&field, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            field
        });
        let input = ui::input(field).cleanable().aria_label(words.clone());
        Search {
            typed: field.read(cx).value().trim().to_owned(),
            field: Some(names::field(words, input).into_any_element()),
        }
    }
}
