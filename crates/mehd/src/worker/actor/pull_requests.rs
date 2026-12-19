use super::Actor;
use crate::{
    now_ms,
    store::{
        Change,
        inbox::{Body, Id, ItemChange, NewItem},
    },
    worker::{
        PrNews, Result, Update,
        pull_requests::{Told, fails, is_known, still_fail, untold_failure, whats_new},
    },
};
use meh_proto::{event::EventKind, pr::PrDetail};

impl Actor {
    pub(super) fn hears_of_its_pull_request(&mut self, news: PrNews) -> Result<()> {
        match news {
            PrNews::Changed(pr) => self.takes_in_whats_new(pr),
            PrNews::GaveUpOn(pr) => self.says_that_checks_still_fail(&pr),
        }
    }

    fn takes_in_whats_new(&mut self, pr: PrDetail) -> Result<()> {
        let store = &self.shared.store;
        let its = store.with(|store| store.pull_request(self.thread))?;
        let known = its.as_ref().map(|its| &its.known);
        if is_known(&pr, known, &self.summary) {
            return Ok(());
        }
        let heard = whats_new(&pr, its.as_ref(), &self.summary, now_ms());
        let mut change = Change {
            events: heard.events,
            items: vec![ItemChange::KnowPullRequest {
                still_fails: fails(&pr),
                pr: Box::new(pr),
            }],
            ..Change::default()
        };
        if let Some(Told { news, fails }) = heard.told {
            change.items.push(ItemChange::Put {
                item: NewItem {
                    id: Id::OfItsLine("pr"),
                    body: Body::PullRequest { news, fails },
                    starts: fails,
                },
                shown_by: Some(0),
            });
        }
        for over in heard.over {
            change.items.push(ItemChange::Put {
                item: NewItem {
                    id: Id::Is(format!("wait:{}", over.id)),
                    body: Body::WaitOver {
                        note: over.note.clone(),
                        detail: over.detail,
                        covers: over.covers,
                    },
                    starts: true,
                },
                shown_by: Some(change.events.len()),
            });
            change.events.push(EventKind::WaitOver {
                id: over.id,
                end: over.end,
                note: over.note,
            });
        }
        let says_it_waits = self.says_it_waits(&change, &self.local.hold);
        let asks_you = heard.asks_you.filter(|_| says_it_waits.is_none());
        self.tells_you(change, asks_you)
    }

    fn says_that_checks_still_fail(&mut self, pr: &PrDetail) -> Result<()> {
        let store = &self.shared.store;
        let its = store.with(|store| store.pull_request(self.thread))?;
        let untold = untold_failure(its, &self.summary);
        let Some(pr) = untold.filter(|untold| untold.head == pr.head) else {
            return Ok(());
        };
        let text = still_fail(&pr);
        let change = Change {
            items: vec![ItemChange::FailureIsTold { commit: pr.head }],
            ..Change::default()
        };
        self.tells_you(change, Some(text))
    }

    fn tells_you(&mut self, mut change: Change, text: Option<String>) -> Result<()> {
        change
            .events
            .extend(text.clone().map(|because| EventKind::Unread {
                unread: true,
                because: Some(because),
            }));
        self.commit(change)?;
        if let Some(text) = text {
            let thread = self.thread;
            let alert = Update::WaitsForYou { thread, text };
            let _ = self.shared.updates.send(alert);
        }
        Ok(())
    }
}
