use super::step::Where;
use crate::phone::ToApp;
use meh_client::{
    board::Board,
    in_html::{CONTINUE, Call, Html, On, Page},
    look::Look,
    views::Clicks,
};
use meh_link::api::views::{ClickInPanel, Looked};
use serde_json::{Value, json};
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

pub enum Its {
    Nothing,
    Stays(Where),
    Here {
        on: Where,
        at: Option<Value>,
        looked: Arc<Looked>,
    },
}

struct Asked {
    number: u64,
    call: Call,
    clicks: Clicks<ClickInPanel>,
}

pub struct InHtml {
    html: Html<ToApp>,
    of: Option<(Where, Option<Value>, Arc<Looked>)>,
    asked: Option<Asked>,
    questions: u64,
}

impl Deref for InHtml {
    type Target = Html<ToApp>;

    fn deref(&self) -> &Self::Target {
        &self.html
    }
}

impl DerefMut for InHtml {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.html
    }
}

fn page(board: &Board, on: &Where, at: Option<&Value>, looked: &Looked) -> Option<Page> {
    let gateway = board.link.as_ref()?.paired().gateway;
    let (extension, its) = match on {
        Where::Panel { thread, panel } => (panel, On::Thread(*thread)),
        Where::Page { page, project } => (page, project.map_or(On::Account, On::Project)),
    };
    let title = &on.place(&board.index)?.name;
    let page = Page::of(
        (gateway, extension, its),
        (&looked.from, looked.page.as_deref()?),
        title,
        at,
    );
    page.filter(|page| page.key.is_there(board))
}

impl InHtml {
    pub fn new(to: ToApp) -> Self {
        Self {
            html: Html::new(to, "meh-app://frame/".into(), meh_pages::BEFORE_A_VIEW),
            of: None,
            asked: None,
            questions: 0,
        }
    }

    pub fn follows(&mut self, its: Its, board: &Board, look: &Look) -> Option<Value> {
        let is_there = || {
            let key = self.html.shows_in();
            key.is_some_and(|key| key.is_there(board))
        };
        let is_the_same = match (&its, &self.of) {
            (Its::Stays(on), Some((shown, ..))) => on == shown,
            (Its::Here { on, at, looked }, Some(shown)) => {
                (on, at) == (&shown.0, &shown.1) && Arc::ptr_eq(looked, &shown.2)
            }
            _ => false,
        };
        if is_the_same && is_there() {
            self.html.looks(look);
            return None;
        }
        let Its::Here { on, at, looked } = its else {
            return self.leaves();
        };
        let Some(page) = page(board, &on, at.as_ref(), &looked) else {
            return self.leaves();
        };
        let is_another = self.html.shows_in() != Some(&page.key);
        let gone = if is_another { self.leaves() } else { None };
        self.html.looks(look);
        self.html.shows(page);
        self.of = Some((on, at, looked));
        gone
    }

    fn leaves(&mut self) -> Option<Value> {
        self.of = None;
        self.html.leaves();
        self.asked.take().map(|_| json!({"heard": "html_asks"}))
    }

    pub fn asks(&mut self, call: Call, words: &str, clicks: Clicks<ClickInPanel>) -> Value {
        self.questions += 1;
        let number = self.questions;
        let asked = Asked {
            number,
            call,
            clicks,
        };
        if let Some(before) = self.asked.replace(asked) {
            self.html.wasnt_confirmed(before.call);
        }
        json!({"heard": "html_asks", "number": number, "words": words, "button": CONTINUE})
    }

    pub fn is_answered(&mut self, number: u64, yes: bool) -> Option<(Call, Clicks<ClickInPanel>)> {
        let Asked { call, clicks, .. } = self.asked.take_if(|its| its.number == number)?;
        if yes {
            return Some((call, clicks));
        }
        self.html.wasnt_confirmed(call);
        None
    }
}
