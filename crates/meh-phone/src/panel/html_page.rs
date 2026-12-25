use super::step::Where;
use crate::phone::ToApp;
use meh_client::{
    board::Board,
    html_page::{CONTINUE, Page, PageHost, PageLocation, RequestRef},
    look::Look,
    views::Clicks,
};
use meh_link::api::views::{ClickInPanel, Looked};
use serde_json::{Value, json};
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

pub enum Visible {
    Nothing,
    Loading(Where),
    Page(Source),
}

pub struct Source {
    pub place: Where,
    pub at: Option<Value>,
    pub looked: Arc<Looked>,
}

struct Confirmation {
    number: u64,
    request: RequestRef,
    clicks: Clicks<ClickInPanel>,
}

pub struct HtmlView {
    host: PageHost<ToApp>,
    source: Option<Source>,
    confirmation: Option<Confirmation>,
    last_number: u64,
}

impl Deref for HtmlView {
    type Target = PageHost<ToApp>;

    fn deref(&self) -> &Self::Target {
        &self.host
    }
}

impl DerefMut for HtmlView {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.host
    }
}

fn page(board: &Board, source: &Source) -> Option<Page> {
    let gateway = board.link.as_ref()?.paired().gateway;
    let (extension, location) = match &source.place {
        Where::Panel { thread, panel } => (panel, PageLocation::Thread(*thread)),
        Where::Page { page, project } => {
            let location = project.map_or(PageLocation::Account, PageLocation::Project);
            (page, location)
        }
    };
    let title = &source.place.place(&board.index)?.name;
    let page = Page::of(
        (gateway, extension, location),
        (&source.looked.from, source.looked.page.as_deref()?),
        title,
        source.at.as_ref(),
    );
    page.filter(|page| page.key.is_available(board))
}

impl HtmlView {
    pub fn new(to: ToApp) -> Self {
        Self {
            host: PageHost::new(to, "meh-app://frame/".into(), meh_pages::VIEW_HEAD),
            source: None,
            confirmation: None,
            last_number: 0,
        }
    }

    pub fn sync(&mut self, visible: Visible, board: &Board, look: &Look) -> Option<Value> {
        let is_the_same = match (&visible, &self.source) {
            (Visible::Loading(place), Some(shown)) => *place == shown.place,
            (Visible::Page(its), Some(shown)) => {
                (&its.place, &its.at) == (&shown.place, &shown.at)
                    && Arc::ptr_eq(&its.looked, &shown.looked)
            }
            _ => false,
        };
        let is_available = || self.host.key().is_some_and(|key| key.is_available(board));
        if is_the_same && is_available() {
            self.host.set_look(look);
            return None;
        }
        let Visible::Page(source) = visible else {
            return self.close();
        };
        let Some(page) = page(board, &source) else {
            return self.close();
        };
        let is_another = self.host.key() != Some(&page.key);
        let closed = if is_another { self.close() } else { None };
        self.host.set_look(look);
        self.host.show(page);
        self.source = Some(source);
        closed
    }

    pub fn retry(&mut self) {
        if self.host.problem().is_some() {
            self.host.unload();
        }
    }

    fn close(&mut self) -> Option<Value> {
        self.source = None;
        self.host.unload();
        self.confirmation
            .take()
            .map(|_| json!({"heard": "confirm_html_action"}))
    }

    pub fn confirm(
        &mut self,
        request: RequestRef,
        question: &str,
        clicks: Clicks<ClickInPanel>,
    ) -> Value {
        self.last_number += 1;
        let number = self.last_number;
        let confirmation = Confirmation {
            number,
            request,
            clicks,
        };
        if let Some(before) = self.confirmation.replace(confirmation) {
            self.host.cancel(before.request);
        }
        json!({
            "heard": "confirm_html_action",
            "number": number,
            "question": question,
            "button": CONTINUE,
        })
    }

    pub fn answer_confirmation(
        &mut self,
        number: u64,
        yes: bool,
    ) -> Option<(RequestRef, Clicks<ClickInPanel>)> {
        let its = self.confirmation.take_if(|its| its.number == number)?;
        if yes {
            return Some((its.request, its.clicks));
        }
        self.host.cancel(its.request);
        None
    }
}
