use crate::{filter_threshold::is_many, formatting};
use meh_proto::{
    event::{PrState, PrStatus, PullRequest},
    pr::display::{PrDisplay, Tone, icon, tone},
    thread::Summary,
};
use serde::Serialize;

const AT_A_GLANCE: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PullRequestsDrawn"))]
pub struct Together {
    pub icon: &'static str,
    pub tone: Tone,
    pub words: String,
    pub says: String,
    pub each: Vec<PrDisplay>,
    pub is_many: bool,
}

impl Together {
    pub fn of(summary: &Summary) -> Option<Self> {
        let all: Vec<_> = summary.pull_requests().collect();
        match all.as_slice() {
            [] => None,
            [one] => Some(Self::one(PrDisplay::from(*one))),
            _ => Some(Self::several(all)),
        }
    }

    fn one(pr: PrDisplay) -> Self {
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
            says: format!(
                "{}, {how}",
                formatting::count(all.len() as u64, "pull request")
            ),
            is_many: is_many(all.len()),
            each: all.into_iter().map(PrDisplay::from).collect(),
        }
    }

    pub fn has_several(&self) -> bool {
        self.each.len() > 1
    }

    pub fn at_a_glance(&self) -> (&[PrDisplay], Option<String>) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::pr::display::samples::every;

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
}
