use crate::{
    hub::Status,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_link::api::connectors::{ConnectorPage, GetConnector};
use meh_proto::id::ConnectorId;
use std::rc::Rc;

#[derive(Default)]
pub(super) struct Seen {
    known: Option<(ConnectorId, Rc<ConnectorPage>)>,
    asking: Option<Asking>,
}

struct Asking {
    of: ConnectorId,
    page: String,
    has_failed: bool,
    _task: Task<()>,
}

impl Seen {
    pub(super) fn start_over(self) -> Self {
        let known = self.known;
        Self {
            known,
            ..Self::default()
        }
    }

    pub(super) fn of(&self, id: ConnectorId) -> Option<Rc<ConnectorPage>> {
        let known = self.known.as_ref().filter(|(its, _)| *its == id);
        known.map(|(_, page)| page.clone())
    }

    pub(super) fn may_ask_again(&mut self) {
        self.asking.take_if(|asked| asked.has_failed);
    }

    fn is_current(&self, id: ConnectorId, page: &str) -> bool {
        self.of(id).is_some_and(|known| known.page == page)
    }

    fn has_asked(&self, id: ConnectorId, page: &str) -> bool {
        let asked = self.asking.as_ref().filter(|asked| asked.of == id);
        asked.is_some_and(|asked| !asked.has_failed || asked.page == page)
    }
}

impl Shell {
    pub fn learn_page(&mut self, cx: &mut Context<Self>) {
        let (At::Connector(id) | At::ConnectorTools(id) | At::ConnectorCalls(id)) = self.at else {
            return;
        };
        let hub = self.hub.read(cx);
        let link = hub.link.clone().filter(|_| hub.status == Status::Online);
        let Some(link) = link else {
            self.fields.connectors.page.asking = None;
            return;
        };
        let Some(state) = hub.index.connectors.get(&id) else {
            return;
        };
        let page = state.page.clone();
        let seen = &self.fields.connectors.page;
        if seen.is_current(id, &page) || seen.has_asked(id, &page) {
            return;
        }
        let asked = link.ask(GetConnector { connector: id });
        let task = cx.spawn(async move |shell, cx| {
            let answer = asked.await;
            let _ = shell.update(cx, |shell, cx| {
                let seen = &mut shell.fields.connectors.page;
                match (answer, &mut seen.asking) {
                    (Ok(page), _) => {
                        seen.known = Some((id, Rc::new(page)));
                        seen.asking = None;
                        cx.notify();
                        shell.learn_page(cx);
                    }
                    (Err(_), Some(asking)) => asking.has_failed = true,
                    (Err(_), None) => {}
                }
            });
        });
        self.fields.connectors.page.asking = Some(Asking {
            of: id,
            page,
            has_failed: false,
            _task: task,
        });
    }
}
