use crate::{hub::Status, panel::Wants, shell::Shell};
use gpui_kit::*;
use meh_link::{
    api::extensions::{AddExtension, ExtensionFrom, GetOfferedExtensions, OfferedExtension, Yours},
    client::ClientError,
};
use meh_proto::extension::Kept;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub enum Take {
    Add,
    Update,
}

#[derive(Default)]
pub struct Seen {
    known: Vec<OfferedExtension>,
    of: Option<BTreeMap<String, Kept>>,
    pub trouble: Option<String>,
    asking: Option<Task<()>>,
    going: BTreeSet<String>,
}

impl Seen {
    pub fn start_over(self) -> Self {
        Self {
            known: self.known,
            ..Self::default()
        }
    }

    pub fn is_going(&self, id: &str) -> bool {
        self.going.contains(id)
    }

    pub fn to_add(&self, kept: &BTreeMap<String, Kept>) -> Vec<OfferedExtension> {
        let known = self.known.iter();
        known
            .filter(|offer| !kept.contains_key(&offer.extension))
            .cloned()
            .collect()
    }

    pub fn updates(&self, kept: &BTreeMap<String, Kept>) -> Vec<OfferedExtension> {
        let is_older = |offer: &&OfferedExtension| {
            let kept = kept.get(&offer.extension);
            matches!(offer.yours, Yours::Older { .. })
                && kept.is_some_and(|kept| kept.mark != offer.mark)
                && Wants::of_an_offer(offer).is_some()
        };
        self.known.iter().filter(is_older).cloned().collect()
    }

    fn heard(&mut self, offers: Vec<OfferedExtension>) {
        (self.known, self.trouble) = (offers, None);
    }
}

impl Shell {
    pub fn look_at_offered_extensions(&mut self, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let Some(link) = hub.link.clone().filter(|_| hub.status == Status::Online) else {
            return;
        };
        self.fields.extensions.of = Some(hub.index.saved().extensions.clone());
        let asked = link.ask(GetOfferedExtensions {});
        self.fields.extensions.asking = Some(cx.spawn(async move |shell, cx| {
            let offers = asked.await;
            let _ = shell.update(cx, |shell, cx| {
                match offers {
                    Ok(offers) => shell.fields.extensions.heard(offers.offers),
                    Err(ClientError::Lost | ClientError::Unreachable { .. }) => {
                        shell.fields.extensions.of = None;
                    }
                    Err(error) => {
                        let why = shell.hub.read(cx).why(&error);
                        let seen = &mut shell.fields.extensions;
                        (seen.known, seen.trouble) = (vec![], Some(why));
                    }
                }
                cx.notify();
            });
        }));
    }

    pub fn look_at_offered_extensions_early(&mut self, cx: &mut Context<Self>) {
        if self.fields.extensions.known.is_empty() {
            self.look_at_offered_extensions(cx);
        }
    }

    pub fn learn_offered_extensions(&mut self, cx: &mut Context<Self>) {
        let kept = &self.hub.read(cx).index.saved().extensions;
        if self.shows_extensions() && self.fields.extensions.of.as_ref() != Some(kept) {
            self.look_at_offered_extensions(cx);
        }
    }

    pub fn take_offers(&mut self, all: Vec<OfferedExtension>, take: Take, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return;
        };
        let ids: Vec<_> = all.iter().map(|offer| offer.extension.clone()).collect();
        self.fields.extensions.going.extend(ids.clone());
        cx.spawn(async move |shell, cx| {
            for offer in all {
                let (extension, mark) = (offer.extension, offer.mark);
                let (what, from) = match take {
                    Take::Add => ("add", ExtensionFrom::Offer { extension, mark }),
                    Take::Update => ("update", ExtensionFrom::Update { extension, mark }),
                };
                if let Err(error) = link.ask(AddExtension { from }).await {
                    let what = format!("Couldn't {what} {}", offer.name);
                    let _ = shell.update(cx, |shell, cx| {
                        let why = shell.hub.read(cx).why(&error);
                        shell.failed(what, &why, cx);
                    });
                }
            }
            let offers = link.ask(GetOfferedExtensions {}).await;
            let _ = shell.update(cx, |shell, cx| {
                let seen = &mut shell.fields.extensions;
                if let Ok(offers) = offers {
                    seen.heard(offers.offers);
                }
                seen.going.retain(|id| !ids.contains(id));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::Package;
    use serde_json::{Value, json};
    use std::prelude::v1::test;

    fn offer(yours: Yours, api: u32, scopes: Value) -> OfferedExtension {
        OfferedExtension {
            extension: "own:toy".into(),
            mark: "2".into(),
            yours,
            api,
            scopes,
            ..OfferedExtension::default()
        }
    }

    #[test]
    fn an_update_is_shown_until_you_have_it_and_if_this_app_can_say_what_it_wants() {
        let older = Yours::Older { wants_more: true };
        let shows = |offer: OfferedExtension, mark: &str| {
            let mut kept = Kept::without_files(&Package::new("{}", ""));
            kept.mark = mark.to_owned();
            let seen = Seen {
                known: vec![offer],
                ..Seen::default()
            };
            let kept = [("own:toy".to_owned(), kept)].into();
            assert!(seen.to_add(&kept).is_empty());
            assert_eq!(seen.to_add(&BTreeMap::new()).len(), 1);
            assert!(seen.updates(&BTreeMap::new()).is_empty());
            !seen.updates(&kept).is_empty()
        };
        assert!(shows(offer(older, 1, json!({"say": true})), "1"));
        assert!(shows(offer(older, 1, Value::Null), "1"));
        assert!(!shows(offer(older, 1, Value::Null), "2"));
        assert!(!shows(offer(older, 99, Value::Null), "1"));
        assert!(!shows(offer(older, 1, json!({"microphone": true})), "1"));
        assert!(!shows(offer(Yours::Own, 1, Value::Null), "1"));
        assert!(!shows(offer(Yours::Current, 1, Value::Null), "1"));
    }
}
