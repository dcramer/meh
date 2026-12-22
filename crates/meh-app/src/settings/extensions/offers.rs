use super::dialog::Dialog;
use crate::{panel::Wants, shell::Shell};
use gpui_kit::*;
use meh_link::api::extensions::{
    AddExtension, ExtensionFrom, OfferedExtension, OfferedExtensions, Yours,
};
use meh_proto::extension::Kept;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Take {
    Add,
    Update,
}

struct Going {
    take: Take,
    ended: Option<u64>,
}

#[derive(Default)]
pub struct State {
    going: BTreeMap<String, Going>,
    pub trouble: Option<String>,
    pub dialog: Option<Dialog>,
}

impl State {
    pub fn start_over(self) -> Self {
        Self {
            going: self.going,
            ..Self::default()
        }
    }

    pub fn is_going(&self, id: &str, take: Take) -> bool {
        self.going.get(id).is_some_and(|its| its.take == take)
    }

    fn begins(&mut self, ids: &[String], take: Take) {
        let going = |id: &String| (id.clone(), Going { take, ended: None });
        self.going.extend(ids.iter().map(going));
    }

    fn ends(&mut self, ids: &[String], now_ms: u64) {
        for id in ids {
            if let Some(its) = self.going.get_mut(id) {
                its.ended = Some(now_ms);
            }
        }
    }

    pub fn follow(&mut self, offers_of_ms: u64) {
        let is_shown = |ended: Option<u64>| ended.is_some_and(|at| at <= offers_of_ms);
        self.going.retain(|_, its| !is_shown(its.ended));
    }
}

pub fn to_add(known: &OfferedExtensions, kept: &BTreeMap<String, Kept>) -> Vec<OfferedExtension> {
    let is_new = |offer: &&OfferedExtension| !kept.contains_key(&offer.extension);
    known.offers.iter().filter(is_new).cloned().collect()
}

pub fn updates(known: &OfferedExtensions, kept: &BTreeMap<String, Kept>) -> Vec<OfferedExtension> {
    let is_older = |offer: &&OfferedExtension| {
        let kept = kept.get(&offer.extension);
        matches!(offer.yours, Yours::Older { .. })
            && kept.is_some_and(|kept| kept.mark != offer.mark)
            && Wants::of_an_offer(offer).is_some()
    };
    known.offers.iter().filter(is_older).cloned().collect()
}

impl Shell {
    pub fn take_offers(&mut self, all: Vec<OfferedExtension>, take: Take, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return;
        };
        let ids: Vec<_> = all.iter().map(|offer| offer.extension.clone()).collect();
        self.fields.extensions.begins(&ids, take);
        cx.spawn(async move |shell, cx| {
            for offer in all {
                let (extension, mark) = (offer.extension.clone(), offer.mark);
                let (what, from) = match take {
                    Take::Add => ("add", ExtensionFrom::Offer { extension, mark }),
                    Take::Update => ("update", ExtensionFrom::Update { extension, mark }),
                };
                let extension = offer.extension;
                if let Err(error) = link.ask(AddExtension { from }).await {
                    let what = format!("Couldn't {what} {}", offer.name);
                    let _ = shell.update(cx, |shell, cx| {
                        let why = shell.hub.read(cx).why(&error);
                        if matches!(take, Take::Add)
                            && shell.couldnt_add_in_dialog(&extension, &why, cx)
                        {
                            return;
                        }
                        shell.failed(what, &why, cx);
                    });
                }
            }
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.extensions.ends(&ids, meh_client::now_ms());
                shell
                    .hub
                    .update(cx, |hub, _| hub.board.looks_for_extensions());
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
    fn its_going_until_the_offers_are_newer() {
        let (mut taking, its) = (State::default(), ["own:toy".to_owned()]);
        taking.begins(&its, Take::Update);
        taking.follow(100);
        assert!(taking.is_going("own:toy", Take::Update));
        assert!(!taking.is_going("own:toy", Take::Add));
        taking.ends(&its, 200);
        taking.follow(100);
        assert!(taking.is_going("own:toy", Take::Update));
        taking.follow(200);
        assert!(!taking.is_going("own:toy", Take::Update));
    }

    #[test]
    fn an_update_is_shown_until_you_have_it_and_if_this_app_can_say_what_it_wants() {
        let older = Yours::Older { wants_more: true };
        let shows = |offer: OfferedExtension, mark: &str| {
            let mut kept = Kept::without_files(&Package::new("{}", ""));
            kept.mark = mark.to_owned();
            let known = OfferedExtensions {
                offers: vec![offer],
                ..OfferedExtensions::default()
            };
            let kept = [("own:toy".to_owned(), kept)].into();
            assert!(to_add(&known, &kept).is_empty());
            assert_eq!(to_add(&known, &BTreeMap::new()).len(), 1);
            assert!(updates(&known, &BTreeMap::new()).is_empty());
            !updates(&known, &kept).is_empty()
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
