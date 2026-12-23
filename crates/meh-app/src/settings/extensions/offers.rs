use super::dialog::Dialog;
use crate::{
    panel::{Listed, Wants},
    shell::Shell,
};
use gpui_kit::*;
use meh_client::acts::InWords as _;
use meh_client::query::Fresh;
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
    has_ended: bool,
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
        let going = |id: &String| {
            (
                id.clone(),
                Going {
                    take,
                    has_ended: false,
                },
            )
        };
        self.going.extend(ids.iter().map(going));
    }

    fn ends(&mut self, ids: &[String]) {
        for id in ids {
            if let Some(its) = self.going.get_mut(id) {
                its.has_ended = true;
            }
        }
    }

    pub fn follow(&mut self, offers: &Fresh) {
        if matches!(offers, Fresh::Now | Fresh::Failed(_)) {
            self.going.retain(|_, its| !its.has_ended);
        }
    }
}

pub fn to_add(known: &OfferedExtensions, listed: &[Listed]) -> Vec<OfferedExtension> {
    let is_listed = |id: &str| listed.iter().any(|it| it.id == id);
    let is_new =
        |offer: &&OfferedExtension| offer.yours == Yours::Nothing && !is_listed(&offer.extension);
    let mut all: Vec<_> = known.offers.iter().filter(is_new).cloned().collect();
    all.sort_by_key(|offer| offer.name.to_lowercase());
    all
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
        let ids: Vec<_> = all.iter().map(|offer| offer.extension.clone()).collect();
        self.fields.extensions.begins(&ids, take);
        let hub = self.hub.clone();
        cx.spawn(async move |shell, cx| {
            for offer in all {
                let (extension, mark) = (offer.extension.clone(), offer.mark);
                let (what, from) = match take {
                    Take::Add => ("add", ExtensionFrom::Offer { extension, mark }),
                    Take::Update => ("update", ExtensionFrom::Update { extension, mark }),
                };
                let adds = AddExtension { from }.said_as(format!("{what} {}", offer.name));
                let doing = hub.update(cx, |hub, cx| hub.does(adds, cx));
                let not_done = match doing.ended().await {
                    Some(Ok(_)) => continue,
                    Some(Err(not_done)) => not_done,
                    None => break,
                };
                let is_shown = shell.update(cx, |shell, cx| {
                    let why = not_done.words();
                    matches!(take, Take::Add)
                        && shell.couldnt_add_in_dialog(&offer.extension, &why, cx)
                });
                if is_shown.unwrap_or(false) {
                    doing.is_heard();
                }
            }
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.extensions.ends(&ids);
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
    use crate::panel::Stands;
    use meh_client::extensions::Kind;
    use meh_proto::{extension::Package, profile::Harness};
    use serde_json::{Value, json};
    use std::prelude::v1::test;

    fn offer(yours: Yours, api: u32, scopes: Value) -> OfferedExtension {
        OfferedExtension {
            extension: "own:toy".into(),
            mark: "2".into(),
            yours,
            ours: json!({"api": api, "scopes": scopes}),
            ..OfferedExtension::default()
        }
    }

    #[test]
    fn its_going_until_the_offers_are_newer() {
        let (mut taking, its) = (State::default(), ["own:toy".to_owned()]);
        taking.begins(&its, Take::Update);
        taking.follow(&Fresh::Now);
        assert!(taking.is_going("own:toy", Take::Update));
        assert!(!taking.is_going("own:toy", Take::Add));
        taking.ends(&its);
        for old in [Fresh::Coming, Fresh::AsOf("As of now".to_owned())] {
            taking.follow(&old);
            assert!(taking.is_going("own:toy", Take::Update));
        }
        taking.follow(&Fresh::Now);
        assert!(!taking.is_going("own:toy", Take::Update));
    }

    #[test]
    fn whats_to_add_is_what_you_dont_have_by_name() {
        let named = |id: &str, name: &str, yours| OfferedExtension {
            extension: id.into(),
            name: name.into(),
            ..offer(yours, 1, Value::Null)
        };
        let known = OfferedExtensions {
            offers: vec![
                named("own:web", "web", Yours::Nothing),
                named("files", "Files", Yours::Nothing),
                named("own:toy", "Toy", Yours::Current),
                named("codex", "Codex", Yours::Nothing),
            ],
            ..OfferedExtensions::default()
        };
        let names = |listed: &[Listed]| {
            let all = to_add(&known, listed).into_iter();
            all.map(|offer| offer.name).collect::<Vec<_>>()
        };
        assert_eq!(names(&[]), ["Codex", "Files", "web"]);
        let codex = Listed {
            id: "codex".into(),
            name: "Codex".into(),
            icon: "puzzle".into(),
            about: String::new(),
            is_experimental: false,
            agent: Some(Harness::Codex),
            kind: Kind::Agent,
            stands: Stands::Works,
        };
        assert_eq!(names(&[codex]), ["Files", "web"], "it was just added");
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
            assert!(to_add(&known, &[]).is_empty());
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
