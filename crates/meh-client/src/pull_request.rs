use crate::{find::is_many, words};
use meh_proto::{
    event::{PrState, PrStatus, PullRequest},
    thread::Summary,
};
use serde::Serialize;

const AT_A_GLANCE: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Quiet,
    Open,
    Failed,
    Queued,
    Merged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PullRequestDrawn"))]
pub struct Drawn {
    pub number: u64,
    pub title: String,
    pub is_open: bool,
    pub url: String,
    pub icon: &'static str,
    pub tone: Tone,
    pub status: String,
    pub says: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PullRequestsDrawn"))]
pub struct Together {
    pub icon: &'static str,
    pub tone: Tone,
    pub words: String,
    pub says: String,
    pub each: Vec<Drawn>,
    pub is_many: bool,
}

impl Together {
    pub fn of(summary: &Summary) -> Option<Self> {
        let all: Vec<_> = summary.pull_requests().collect();
        match all.as_slice() {
            [] => None,
            [one] => Some(Self::one(Drawn::from(*one))),
            _ => Some(Self::several(all)),
        }
    }

    fn one(pr: Drawn) -> Self {
        Self {
            icon: pr.icon,
            tone: pr.tone,
            words: format!("#{}", pr.number),
            says: pr.says.clone(),
            each: vec![pr],
            is_many: false,
        }
    }

    fn several(mut all: Vec<&PullRequest>) -> Self {
        all.sort_by(|one, other| one.by_urgency(other));
        let count = |is_it: fn(&PullRequest) -> bool| all.iter().filter(|pr| is_it(pr)).count();
        let broken = count(|pr| pr.status.needs_a_fix());
        let (open, merged) = (
            count(|pr| pr.state.is_open()),
            count(|pr| pr.state == PrState::Merged),
        );
        let looks_like = match (broken, open, merged) {
            (1.., ..) => PrStatus::ChecksFail,
            (0, 0, 1..) => PrStatus::Merged,
            _ => PrStatus::Open,
        };
        let how = match (broken, open) {
            (1, _) => "1 needs a fix".to_owned(),
            (2.., _) => format!("{broken} need a fix"),
            (0, 0) if merged == all.len() => "all merged".to_owned(),
            (0, 0) => "none open".to_owned(),
            (0, _) => format!("{open} open"),
        };
        Self {
            icon: icon(looks_like),
            tone: tone(looks_like),
            words: all.len().to_string(),
            says: format!("{}, {how}", words::count(all.len() as u64, "pull request")),
            is_many: is_many(all.len()),
            each: all.into_iter().map(Drawn::from).collect(),
        }
    }

    pub fn has_several(&self) -> bool {
        self.each.len() > 1
    }

    pub fn at_a_glance(&self) -> (&[Drawn], Option<String>) {
        let few = self.each.len().min(AT_A_GLANCE);
        let (first, rest) = self.each.split_at(few);
        let open = rest.iter().filter(|pr| pr.is_open).count();
        let more = match (rest.len(), open) {
            (0, _) => return (first, None),
            (more, 0) => format!("{more} more"),
            (more, open) if open == more => format!("{more} more, open"),
            (more, open) => format!("{more} more, {open} of them open"),
        };
        (first, Some(more))
    }
}

impl Drawn {
    pub fn is_called(&self, words: &str) -> bool {
        let name = format!("#{} {}", self.number, self.title).to_lowercase();
        let words = words.to_lowercase();
        words.split_whitespace().all(|word| name.contains(word))
    }
}

impl From<&PullRequest> for Drawn {
    fn from(pr: &PullRequest) -> Self {
        Self {
            number: pr.number,
            title: match pr.title.as_str() {
                "" => format!("Pull request #{}", pr.number),
                title => title.to_owned(),
            },
            is_open: pr.is_open(),
            url: pr.url.clone(),
            icon: icon_of(pr),
            tone: tone(pr.status),
            status: status(pr),
            says: says(pr),
        }
    }
}

pub fn icon(status: PrStatus) -> &'static str {
    match status {
        PrStatus::Draft => "git-pull-request-draft",
        PrStatus::Conflicts => "git-merge-conflict",
        PrStatus::MergesItself | PrStatus::Queued => "git-pull-request-arrow",
        PrStatus::Merged => "git-merge",
        PrStatus::Closed => "git-pull-request-closed",
        PrStatus::ChecksFail
        | PrStatus::ChangesRequested
        | PrStatus::Dropped
        | PrStatus::ChecksRun
        | PrStatus::InReview
        | PrStatus::Blocked
        | PrStatus::Open
        | PrStatus::Ready
        | PrStatus::Behind => "git-pull-request",
    }
}

fn icon_of(pr: &PullRequest) -> &'static str {
    match (pr.state, pr.status) {
        (PrState::Draft, status) if status != PrStatus::Conflicts => icon(PrStatus::Draft),
        (_, status) => icon(status),
    }
}

pub fn tone(status: PrStatus) -> Tone {
    match status {
        PrStatus::Conflicts
        | PrStatus::ChecksFail
        | PrStatus::ChangesRequested
        | PrStatus::Dropped => Tone::Failed,
        PrStatus::Draft
        | PrStatus::ChecksRun
        | PrStatus::InReview
        | PrStatus::Blocked
        | PrStatus::Open
        | PrStatus::Closed => Tone::Quiet,
        PrStatus::MergesItself | PrStatus::Ready | PrStatus::Behind => Tone::Open,
        PrStatus::Queued => Tone::Queued,
        PrStatus::Merged => Tone::Merged,
    }
}

fn status(pr: &PullRequest) -> String {
    let is_draft_too = pr.state == PrState::Draft && pr.status != PrStatus::Draft;
    match is_draft_too {
        true => format!("Draft, {}", in_a_sentence(pr.status.words())),
        false => pr.status.words().to_owned(),
    }
}

fn says(pr: &PullRequest) -> String {
    let status = in_a_sentence(&status(pr));
    format!("Pull request #{}, {status}", pr.number)
}

fn in_a_sentence(words: &str) -> String {
    let (first, rest) = words.split_at(1);
    first.to_lowercase() + rest
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_proto::event::Checks;

    pub(crate) fn every() -> Vec<PullRequest> {
        let is = |status| PullRequest {
            node: String::new(),
            title: String::new(),
            number: 482,
            url: "https://example.com/482".into(),
            state: match status {
                PrStatus::Draft => PrState::Draft,
                PrStatus::Merged => PrState::Merged,
                PrStatus::Closed => PrState::Closed,
                _ => PrState::Open,
            },
            checks: Checks::None,
            changes_requested: false,
            status,
        };
        let failing = PullRequest {
            state: PrState::Draft,
            ..is(PrStatus::ChecksFail)
        };
        let conflicting = PullRequest {
            state: PrState::Draft,
            ..is(PrStatus::Conflicts)
        };
        let all = PrStatus::ALL.map(is).into_iter();
        all.chain([failing, conflicting]).collect()
    }

    #[test]
    fn red_is_what_needs_a_fix_and_yellow_only_the_queue() {
        for status in PrStatus::ALL {
            let (tone, needs_a_fix) = (tone(status), status.needs_a_fix());
            assert_eq!(tone == Tone::Failed, needs_a_fix, "{status:?}");
            let is_queued = status == PrStatus::Queued;
            assert_eq!(tone == Tone::Queued, is_queued, "{status:?}");
        }
    }

    #[test]
    fn a_draft_looks_like_one_unless_it_has_conflicts() {
        let drafts = every().into_iter().filter(|pr| pr.state == PrState::Draft);
        let drawn: Vec<_> = drafts.map(|pr| Drawn::from(&pr)).collect();
        let icons: Vec<_> = drawn.iter().map(|it| it.icon).collect();
        let draft = "git-pull-request-draft";
        assert_eq!(icons, [draft, draft, "git-merge-conflict"]);
        assert_eq!(drawn[0].says, "Pull request #482, draft");
        assert_eq!(drawn[1].says, "Pull request #482, draft, checks failed");
    }

    #[test]
    fn several_are_their_total_and_only_red_or_merged_when_thats_true() {
        use PrStatus::{ChangesRequested, ChecksFail, ChecksRun, Closed, Draft, Merged, Ready};
        let together = |statuses: &[PrStatus]| {
            let mut summary = crate::sidebar::tests::summary("t");
            for (number, status) in (1..).zip(statuses) {
                let its = every().into_iter().find(|pr| pr.status == *status);
                let pr = PullRequest {
                    number,
                    ..its.unwrap()
                };
                let earlier = summary.pr.replace(pr);
                summary.other_prs.extend(earlier);
            }
            Together::of(&summary)
        };
        assert_eq!(together(&[]), None);
        let one = together(&[Ready]).unwrap();
        assert_eq!((one.tone, &*one.words), (Tone::Open, "#1"));
        assert!(!one.has_several());
        let (open, merged) = ("git-pull-request", "git-merge");
        for (statuses, icon, tone, says) in [
            (
                &[Merged, Ready][..],
                open,
                Tone::Quiet,
                "2 pull requests, 1 open",
            ),
            (
                &[ChecksRun, Draft],
                open,
                Tone::Quiet,
                "2 pull requests, 2 open",
            ),
            (
                &[Merged, ChecksFail],
                open,
                Tone::Failed,
                "2 pull requests, 1 needs a fix",
            ),
            (
                &[ChangesRequested, Ready, ChecksFail],
                open,
                Tone::Failed,
                "3 pull requests, 2 need a fix",
            ),
            (
                &[Merged, Merged],
                merged,
                Tone::Merged,
                "2 pull requests, all merged",
            ),
            (
                &[Merged, Closed],
                merged,
                Tone::Merged,
                "2 pull requests, none open",
            ),
            (
                &[Closed, Closed],
                open,
                Tone::Quiet,
                "2 pull requests, none open",
            ),
        ] {
            let its = together(statuses).unwrap();
            assert_eq!((its.icon, its.tone), (icon, tone), "{statuses:?}");
            assert_eq!(its.words, statuses.len().to_string());
            assert_eq!(its.says, says);
        }
        let its = together(&[Merged, ChecksFail, Closed, Ready]).unwrap();
        let numbers: Vec<_> = its.each.iter().map(|pr| pr.number).collect();
        assert_eq!(numbers, [2, 4, 1, 3]);
        let more = |statuses: &[PrStatus]| {
            let its = together(statuses).unwrap();
            let (first, more) = its.at_a_glance();
            (first.len(), more)
        };
        let says = |words: &str| Some(words.to_owned());
        assert_eq!(more(&[Ready]), (1, None));
        assert_eq!(more(&[Ready, Merged, Closed]), (3, None));
        assert_eq!(more(&[Ready; 4]), (3, says("1 more, open")));
        assert_eq!(more(&[Merged; 5]), (3, says("2 more")));
        let many = [[Ready; 5], [Merged; 5]].concat();
        assert_eq!(more(&many), (3, says("7 more, 2 of them open")));
    }

    #[test]
    fn it_says_where_to_open_it() {
        for pr in every() {
            let drawn = serde_json::to_value(Drawn::from(&pr)).unwrap();
            assert_eq!(drawn["url"], "https://example.com/482");
        }
    }
}
