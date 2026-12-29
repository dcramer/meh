use crate::{
    event::PullRequest,
    pr::{
        PrCard, Size,
        display::{PrDisplay, Tone},
        lasting_name,
    },
    remote::parts_of_a_link,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Made"))]
pub struct PrCardView {
    pub names: Vec<String>,
    pub title: String,
    pub icon: String,
    pub tone: Tone,
    pub says: String,
    pub more: Option<String>,
    pub facts: Vec<PrCardFact>,
    pub link: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Fact"))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum PrCardFact {
    Words { spare: String, words: String },
    Lines { added: u64, removed: u64 },
}

impl PrCardView {
    pub fn by(pr: &PullRequest, card: Option<&PrCard>) -> Option<Self> {
        let is_over = !pr.is_open() && !pr.title.is_empty();
        if card.is_none() && !is_over {
            return None;
        }
        let now = card.map_or_else(|| pr.clone(), |card| card.is_now(pr));
        let link = card.map_or(&pr.url, |card| &card.url);
        let its = PrDisplay::from(&now);
        let its_own = lasting_name(&pr.node, &pr.url).into_owned();
        let mut names = vec![its_own, pr.url.clone(), link.clone()];
        names.retain(|name| !name.is_empty());
        names.dedup();
        let number = PrCardFact::Words {
            spare: repository(link),
            words: format!("#{}", its.number),
        };
        let size = card.and_then(|card| card.size).map(facts_of);
        Some(Self {
            names,
            title: its.title,
            icon: its.icon.to_owned(),
            tone: its.tone,
            says: format!("{}.", its.says),
            more: card.and_then(|card| card.trouble.clone()),
            facts: [number]
                .into_iter()
                .chain(size.into_iter().flatten())
                .collect(),
            link: link.clone(),
        })
    }
}

fn repository(link: &str) -> String {
    match parts_of_a_link(link).as_deref() {
        Some([owner, name, "pull", ..]) => format!("{owner}/{name}"),
        _ => String::new(),
    }
}

fn facts_of(size: Size) -> [PrCardFact; 2] {
    let files = match size.files {
        1 => "1 file".to_owned(),
        files => format!("{files} files"),
    };
    [
        PrCardFact::Lines {
            added: size.added,
            removed: size.removed,
        },
        PrCardFact::Words {
            spare: files,
            words: String::new(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Checks, PrState, PrStatus};

    const ADDRESS: &str = "https://github.com/Acme/api/pull/12";

    fn pr(state: PrState, status: PrStatus) -> PullRequest {
        PullRequest {
            node: "PR_1".into(),
            number: 12,
            url: ADDRESS.into(),
            title: "Refresh each token once".into(),
            state,
            checks: Checks::None,
            changes_requested: false,
            status,
        }
    }

    fn card(url: &str, status: Option<PrStatus>) -> PrCard {
        PrCard {
            number: 12,
            url: url.into(),
            title: "Refresh tokens".into(),
            state: PrState::Draft,
            status,
            size: Some(Size {
                files: 1,
                added: 182,
                removed: 40,
            }),
            trouble: Some("couldn't reach GitHub".into()),
        }
    }

    fn words(spare: &str, words: &str) -> PrCardFact {
        PrCardFact::Words {
            spare: spare.into(),
            words: words.into(),
        }
    }

    #[test]
    fn a_pull_request_is_what_the_gateway_knows_of_it_now() {
        let pr = pr(PrState::Open, PrStatus::ChecksFail);
        let made = PrCardView::by(&pr, Some(&card(ADDRESS, None))).unwrap();
        assert_eq!(made.names, ["PR_1", ADDRESS]);
        let mut elsewhere = pr.clone();
        elsewhere.url = "https://git.acme.dev/Acme/api/pull/12".into();
        let its = PrCardView::by(&elsewhere, Some(&card(&elsewhere.url, None))).unwrap();
        assert_eq!(its.names, ["https://git.acme.dev/#PR_1", &elsewhere.url]);
        assert_eq!(made.title, "Refresh tokens");
        assert_eq!(made.icon, "git-pull-request-draft");
        assert_eq!(made.tone, Tone::Failed);
        assert_eq!(made.says, "Pull request #12, draft, checks failed.");
        assert_eq!(made.more.as_deref(), Some("couldn't reach GitHub"));
        let lines = PrCardFact::Lines {
            added: 182,
            removed: 40,
        };
        let facts = [words("Acme/api", "#12"), lines, words("1 file", "")];
        assert_eq!(made.facts, facts);
    }

    #[test]
    fn after_a_rename_it_has_both_addresses_and_opens_the_new_one() {
        let new = "https://github.com/acme/backend/pull/12";
        let pr = pr(PrState::Open, PrStatus::Open);
        let made = PrCardView::by(&pr, Some(&card(new, None))).unwrap();
        assert_eq!(made.names, ["PR_1", ADDRESS, new]);
        assert_eq!(made.link, new);
        assert_eq!(made.facts[0], words("acme/backend", "#12"));
    }

    #[test]
    fn only_one_thats_over_has_a_card_once_the_gateway_forgot_it() {
        assert_eq!(
            PrCardView::by(&pr(PrState::Open, PrStatus::Open), None),
            None
        );
        let merged = pr(PrState::Merged, PrStatus::Merged);
        let made = PrCardView::by(&merged, None).unwrap();
        assert_eq!(made.title, "Refresh each token once");
        assert_eq!(made.facts, [words("Acme/api", "#12")]);
        let untitled = PullRequest {
            title: String::new(),
            ..merged
        };
        assert_eq!(PrCardView::by(&untitled, None), None);
    }
}
