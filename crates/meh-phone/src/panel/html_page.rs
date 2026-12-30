use super::query::Where;
use crate::phone::ToApp;
use meh_client::{
    client_state::ClientState,
    html_page::{CONTINUE, Page, PageHost, PageLocation, RequestRef},
    theme::ThemePalette,
    views::Clicks,
};
use meh_link::{
    api::views::{ClickInPanel, Looked},
    shared::PromptSource,
};
use meh_proto::thread::ThreadTarget;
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
    pub is_fresh: bool,
}

pub enum Confirmed {
    Action {
        request: RequestRef,
        clicks: Box<Clicks<ClickInPanel>>,
    },
    Prompt {
        text: String,
        target: Option<ThreadTarget>,
        source: Option<PromptSource>,
    },
}

struct Confirmation {
    number: u64,
    from_html: bool,
    what: Confirmed,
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

fn page(board: &ClientState, source: &Source) -> Option<Page> {
    let gateway = board.link.as_ref()?.paired().gateway;
    let (extension, named, location) = match &source.place {
        Where::Space { .. } | Where::Artifact { .. } => return None,
        Where::Panel { thread, panel } => (panel, None, PageLocation::Thread(*thread)),
        Where::Page {
            page,
            named,
            project,
        } => {
            let location = project.map_or(PageLocation::Account, PageLocation::Project);
            (page, *named, location)
        }
    };
    let title = &source.place.place(&board.index)?.name;
    let page = Page::of(
        (gateway, extension, named, location),
        (&source.looked.from, source.looked.page.as_deref()?),
        title,
        source.at.as_ref(),
    );
    page.filter(|page| page.key.is_available(board))
}

impl HtmlView {
    pub fn new(to: ToApp) -> Self {
        Self {
            host: PageHost::new(
                to,
                "meh-app://frame/".into(),
                meh_pages::VIEW_HEAD,
                meh_proto::ui::html_page::Platform::Mobile,
            ),
            source: None,
            confirmation: None,
            last_number: 0,
        }
    }

    pub fn sync(
        &mut self,
        visible: Visible,
        board: &ClientState,
        look: &ThemePalette,
    ) -> Option<Value> {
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
        let is_fresh = source.is_fresh;
        self.host.set_look(look);
        self.host.show_fresh(page, is_fresh);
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
        let dismissed = self
            .confirmation
            .take_if(|its| its.from_html)
            .map(|_| json!({"heard": "confirm_html_action"}));
        self.host.set_covered(self.confirmation.is_some());
        dismissed
    }

    pub fn dismiss_native_confirmation(&mut self) -> Option<Value> {
        let dismissed = self
            .confirmation
            .take_if(|its| !its.from_html)
            .map(|_| json!({"heard": "confirm_html_action"}));
        self.host.set_covered(self.confirmation.is_some());
        dismissed
    }

    pub fn confirm(
        &mut self,
        request: RequestRef,
        question: &str,
        clicks: Clicks<ClickInPanel>,
    ) -> Value {
        self.ask_confirmation(
            question,
            CONTINUE,
            true,
            Confirmed::Action {
                request,
                clicks: Box::new(clicks),
            },
        )
    }

    pub fn confirm_prompt(
        &mut self,
        question: &str,
        text: String,
        target: Option<ThreadTarget>,
        source: Option<PromptSource>,
        from_html: bool,
    ) -> Value {
        self.ask_confirmation(
            question,
            "Replace",
            from_html,
            Confirmed::Prompt {
                text,
                target,
                source,
            },
        )
    }

    fn ask_confirmation(
        &mut self,
        question: &str,
        button: &str,
        from_html: bool,
        what: Confirmed,
    ) -> Value {
        self.last_number += 1;
        let number = self.last_number;
        let confirmation = Confirmation {
            number,
            from_html,
            what,
        };
        if let Some(Confirmation {
            what: Confirmed::Action { request, .. },
            ..
        }) = self.confirmation.replace(confirmation)
        {
            self.host.cancel(request);
        }
        self.host.set_covered(true);
        json!({
            "heard": "confirm_html_action",
            "number": number,
            "question": question,
            "button": button,
        })
    }

    pub fn answer_confirmation(&mut self, number: u64, yes: bool) -> Option<Confirmed> {
        let its = self.confirmation.take_if(|its| its.number == number)?;
        self.host.set_covered(false);
        if yes {
            return Some(its.what);
        }
        if let Confirmed::Action { request, .. } = its.what {
            self.host.cancel(request);
        }
        None
    }
}
