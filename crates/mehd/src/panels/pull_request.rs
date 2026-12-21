use super::{Context, Panel, plural, show};
use crate::adapter::Reply;
use crate::words::{say, whole_sentence};
use meh_link::{
    answer::Failure,
    shared::{Archiving, GITHUB, State},
};
use meh_proto::{
    content::Block,
    event::{PrState, PrStatus},
    known::Known,
    pr::{
        CheckState, Comment, Dropped, Mergeable, PULL_REQUEST_PANEL, PrChange, PrDetail, Verdict,
        all_passed,
    },
    ui::{Button, EXTENSION_PAGE, Glance, Icon, Row, Shown, Tab, View},
};
use meh_thread::{FIND_OUT_WHY, ONLY_ITS_OWN, RESOLVE};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub struct PullRequest;

const OPEN: &str = "Commit what's left, then open a pull request with meh's pr_open tool.";

#[derive(Deserialize)]
#[serde(untagged)]
enum Action {
    Change(PrChange),
    Tell(Tell),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Tell {
    Open,
    Fix { comment: String },
    FixIt,
}

impl Panel for PullRequest {
    fn id(&self) -> &'static str {
        PULL_REQUEST_PANEL
    }

    fn name(&self) -> &'static str {
        "Pull request"
    }

    fn icon(&self) -> &'static str {
        "git-pull-request"
    }

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        if context.desk.worker().is_chat(context.thread)
            || context.desk.worker().is_folder(context.thread)
            || context.desk.uses_github().is_err()
        {
            return None;
        }
        let pr = context.desk.known_pr(context.thread);
        let is_running = context
            .desk
            .worker()
            .summary(context.thread)
            .is_ok_and(|summary| summary.now().is_running());
        let next = match &pr {
            _ if not_signed_in(&context.desk.state()).is_some() => None,
            Some(pr) => next(pr, is_running),
            None => (!is_running && context.desk.is_on_github(context.thread))
                .then(|| Button::new("Open a pull request", json!(Tell::Open))),
        };
        Some(Tab {
            glance: pr.as_ref().map(glance),
            next,
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            if !action.is_null() {
                perform(&context, serde_json::from_value(action).map_err(say)?).await?;
            }
            context.desk.look_for_pushes(vec![context.thread]).await;
            overview(&context).await.map(show)
        })
    }
}

fn glance(pr: &PrDetail) -> Glance {
    Glance {
        failed: pr.status().needs_a_fix(),
        ..Glance::new(format!("#{}", pr.number), headline(pr))
    }
}

fn next(pr: &PrDetail, is_running: bool) -> Option<Button> {
    if is_running && pr.status().needs_a_fix() {
        return None;
    }
    let is_forced = |button: &Button| !button.primary && button.does == to_merge(pr).does;
    steps(pr).into_iter().find(|button| !is_forced(button))
}

fn steps(pr: &PrDetail) -> Vec<Button> {
    let may_merge = pr.state == PrState::Open && pr.mergeable == Mergeable::Yes;
    let merge = || may_merge.then(|| to_merge(pr));
    let ready = || (pr.state == PrState::Draft).then(to_get_ready);
    let fix = || Some(Button::new("Ask the agent to fix", json!(Tell::FixIt)).primary());
    let later = || pr.merging.can_wait.then(|| to_merge_when_ready(pr));
    let steps = match pr.status() {
        PrStatus::Conflicts => [fix(), ready()],
        PrStatus::ChecksFail | PrStatus::ChangesRequested | PrStatus::Dropped => {
            [fix(), ready().or_else(merge)]
        }
        PrStatus::Draft => [ready().map(Button::primary), None],
        PrStatus::ChecksRun | PrStatus::InReview | PrStatus::Blocked => {
            [later().or_else(merge), None]
        }
        PrStatus::Open => [Some(to_merge(pr)), None],
        PrStatus::MergesItself => [Some(to_not_merge("Turn off auto-merge")), None],
        PrStatus::Queued => [Some(to_not_merge("Take out of the queue")), None],
        PrStatus::Ready => [Some(to_merge(pr).primary()), None],
        PrStatus::Behind => {
            let update = Button::new("Update branch", json!(PrChange::UpdateBranch));
            [Some(update.primary()), None]
        }
        PrStatus::Merged | PrStatus::Closed => [None, None],
    };
    steps.into_iter().flatten().collect()
}

fn to_get_ready() -> Button {
    Button::new("Mark ready for review", json!(PrChange::Ready))
}

fn to_merge(pr: &PrDetail) -> Button {
    let has_failed = pr.status() == PrStatus::ChecksFail;
    let but = if has_failed { "A check failed. " } else { "" };
    let (label, question) = match pr.merging.has_queue {
        true => (
            "Add to merge queue",
            format!("{but}Add #{} to the merge queue?", pr.number),
        ),
        false => (
            pr.merges_by.label(),
            format!("{but}Merge #{} into {}?", pr.number, pr.goes_into()),
        ),
    };
    Button::new(label, json!(PrChange::Merge)).confirm(question)
}

fn to_merge_when_ready(pr: &PrDetail) -> Button {
    let into = pr.goes_into();
    let question = format!("Merge #{} into {into} once GitHub allows it?", pr.number);
    Button::new("Merge when ready", json!(PrChange::MergeWhenReady)).confirm(question)
}

fn to_not_merge(label: &str) -> Button {
    Button::new(label, json!(PrChange::DontMerge))
}

async fn perform(context: &Context<'_>, action: Action) -> Result<(), Failure> {
    let Context {
        desk,
        thread,
        device,
    } = *context;
    let known = || {
        let pr = desk.known_pr(thread);
        pr.ok_or("this thread has no pull request")
    };
    let text = match action {
        Action::Change(change) => return desk.change_pr(thread, change).await.map(drop),
        Action::Tell(Tell::Open) => OPEN.to_owned(),
        Action::Tell(Tell::Fix { comment }) => {
            let pr = known()?;
            let found = pr.comments.iter().find(|its| its.id == comment);
            fix(found.ok_or("that comment is gone")?)
        }
        Action::Tell(Tell::FixIt) => fix_it(&known()?),
    };
    let sent = desk.worker().send(thread, vec![Block::text(text)], device);
    sent.await.map_err(say)?;
    Ok(())
}

fn fix_it(pr: &PrDetail) -> String {
    let number = pr.number;
    match pr.status() {
        PrStatus::Conflicts => format!("{} {RESOLVE}", pr.says_it_conflicts()),
        PrStatus::Dropped => format!("{} {FIND_OUT_WHY}", pr.says_it_dropped()),
        PrStatus::ChangesRequested => format!(
            "Changes were requested on #{number}. Read the reviews and comments with meh's \
             pr_status tool, make the changes, then push."
        ),
        _ => {
            let failed = pr.checks.iter();
            let failed = failed.filter(|check| check.state == CheckState::Failed);
            let list = failed.map(|check| {
                let url = check.url.as_deref().unwrap_or("no link");
                format!("- {}: {url}", check.name)
            });
            let list = list.collect::<Vec<_>>().join("\n");
            format!("These checks failed on #{number}:\n{list}\n\nFind out why. {ONLY_ITS_OWN}")
        }
    }
}

fn fix(comment: &Comment) -> String {
    let place = match (&comment.path, comment.line) {
        (Some(path), Some(line)) => format!(" on {path}, line {line}"),
        (Some(path), None) => format!(" on {path}"),
        _ => String::new(),
    };
    let quoted = comment
        .body
        .lines()
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>();
    format!(
        "Please fix this review comment from {}{place}, then push:\n\n{}",
        comment.author,
        quoted.join("\n")
    )
}

fn not_signed_in(settings: &State) -> Option<View> {
    let kept = settings.extensions.get(GITHUB)?;
    let id = GITHUB.parse().ok()?;
    let has_expired = settings.has_expired(id);
    if settings.is_signed_in(id) && !has_expired {
        return None;
    }
    let (title, text) = match has_expired {
        true => (
            "GitHub's sign-in expired",
            "Pull requests show up here once you sign in again.",
        ),
        false => (
            "GitHub isn't signed in",
            "Pull requests show up here once it is.",
        ),
    };
    let its_page = format!("{EXTENSION_PAGE}{GITHUB}");
    let can_sign_in = kept.account().is_some_and(|its| its.can_sign_in());
    Some(match can_sign_in {
        true => View::Nothing {
            title: title.into(),
            text: text.into(),
            button: Some(Button::link("Sign in", its_page)),
        },
        false => View::nothing(title, "This build of meh can't sign in."),
    })
}

async fn overview(context: &Context<'_>) -> Result<View, Failure> {
    let Context { desk, thread, .. } = *context;
    desk.uses_github()?;
    if let Some(view) = not_signed_in(&desk.state()) {
        return Ok(view);
    }
    let Some(Known {
        is: pr, trouble, ..
    }) = desk.read_pr(thread).await?
    else {
        return Ok(View::nothing(
            "No pull request yet",
            "Once the agent opens one, it shows up here.",
        ));
    };
    let summary = desk.worker().summary(thread).map_err(say)?;
    let stays = summary.pinned || summary.restored || summary.archived.is_some();
    let goes = !stays && desk.goes_by_itself(thread).await?;
    let rules = goes.then(Archiving::default);
    let trouble = trouble.map(|text| View::Quiet { text });
    let shown = pull_request(&pr, rules.as_ref());
    Ok(View::Column {
        children: trouble.into_iter().chain(shown).collect(),
    })
}

fn archives(after_ms: Option<u64>, what: &str) -> String {
    const HOUR: u64 = 60 * 60 * 1000;
    let Some(after) = after_ms else {
        return String::new();
    };
    let after = match after / HOUR {
        0 => "shortly".to_owned(),
        hours @ 1..24 => plural(hours as usize, "hour"),
        hours => plural(hours as usize / 24, "day"),
    };
    format!("Archives {after} after {what}.")
}

fn headline(pr: &PrDetail) -> String {
    let status = pr.status();
    match status {
        PrStatus::Conflicts => format!("Conflicts with {}", pr.goes_into()),
        PrStatus::ChecksFail => match pr.failed_checks().as_slice() {
            [name] => format!("{name} failed"),
            failed => format!("{} failed", plural(failed.len(), "check")),
        },
        PrStatus::MergesItself if pr.merging.needs_review => "Merges once it's approved".into(),
        PrStatus::MergesItself if is_checked(pr) => "Merges when checks pass".into(),
        PrStatus::Queued => match pr.merging.queued.as_ref().map_or(0, |it| it.position) {
            0 => status.words().into(),
            position => format!("{} in the merge queue", nth(position)),
        },
        PrStatus::Ready if pr.merging.has_queue => "Ready for the merge queue".into(),
        PrStatus::Behind => format!("Behind {}", pr.goes_into()),
        _ => status.words().into(),
    }
}

fn is_checked(pr: &PrDetail) -> bool {
    let mut checks = pr.checks.iter();
    checks.any(|check| check.state == CheckState::Running)
}

fn nth(position: u64) -> String {
    let ending = match (position % 10, position % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{position}{ending}")
}

fn details(pr: &PrDetail, rules: Option<&Archiving>) -> String {
    let about_the_status = match pr.status() {
        PrStatus::Merged => return archives(rules.and_then(|it| it.merged_after_ms), "merging"),
        PrStatus::Closed => return archives(rules.and_then(|it| it.closed_after_ms), "closing"),
        PrStatus::Dropped => pr
            .merging
            .dropped
            .and_then(Dropped::why)
            .map(whole_sentence),
        PrStatus::MergesItself => {
            let who = pr.merging.set_by.as_ref();
            who.map(|who| format!("{who} turned on auto-merge."))
        }
        PrStatus::Queued => {
            let queued = pr.merging.queued.as_ref();
            queued.map(|queued| format!("Added by {}.", queued.by))
        }
        PrStatus::Blocked => Some(format!("{} asks for more than it has.", pr.goes_into())),
        PrStatus::Behind => Some("It has to be up to date before it can merge.".to_owned()),
        _ => None,
    };
    let all = [
        about_the_status,
        about_the_checks(pr).filter(|_| pr.status() != PrStatus::Dropped),
        about_the_reviews(pr),
        about_the_comments(pr),
    ];
    all.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

fn about_the_checks(pr: &PrDetail) -> Option<String> {
    let of = |state| {
        pr.checks
            .iter()
            .filter(|check| check.state == state)
            .count()
    };
    let all = pr.checks.len() - of(CheckState::Skipped);
    Some(match (of(CheckState::Passed), all) {
        (_, 0) => return None,
        (passed, all) if passed == all => all_passed(all),
        (passed, all) => format!("{passed} of {} passed.", plural(all, "check")),
    })
}

fn about_the_reviews(pr: &PrDetail) -> Option<String> {
    let by = |verdict| {
        let its = pr.reviews.iter().filter(|review| review.verdict == verdict);
        let names: Vec<_> = its.map(|review| review.author.as_str()).collect();
        (!names.is_empty()).then(|| names.join(" and "))
    };
    if pr.changes_requested {
        let names = by(Verdict::ChangesRequested)?;
        return Some(format!("{names} asked for changes."));
    }
    by(Verdict::Approved).map(|names| format!("Approved by {names}."))
}

fn about_the_comments(pr: &PrDetail) -> Option<String> {
    let comments = pr.comments.iter();
    let open = comments.filter(|it| it.path.is_some() && !it.resolved);
    let open = open.count();
    (open > 0).then(|| format!("{}.", plural(open, "open comment")))
}

fn pull_request(pr: &PrDetail, rules: Option<&Archiving>) -> Vec<View> {
    let mut views = vec![
        View::Heading {
            text: format!("Pull request #{}", pr.number),
        },
        View::Text { text: headline(pr) },
    ];
    let details = Some(details(pr, rules)).filter(|text| !text.is_empty());
    views.extend(details.map(|text| View::Quiet { text }));
    let mut buttons = steps(pr);
    if pr.state == PrState::Open && !pr.yours {
        buttons.push(Button::new("Approve", json!(PrChange::Approve)));
    }
    buttons.push(Button::link("Open on GitHub", &pr.url));
    views.push(View::Buttons { buttons });

    let open = matches!(pr.state, PrState::Draft | PrState::Open);
    if !pr.checks.is_empty() {
        views.push(View::Heading {
            text: "Checks".to_owned(),
        });
        let rows = pr.checks.iter().map(|check| Row {
            icon: Some(match check.state {
                CheckState::Passed => Icon::Passed,
                CheckState::Failed => Icon::Failed,
                CheckState::Running => Icon::Running,
                CheckState::Skipped => Icon::Skipped,
            }),
            title: check.name.clone(),
            buttons: check
                .url
                .iter()
                .map(|url| Button::link("Details", url))
                .collect(),
            ..Row::default()
        });
        views.push(View::rows(rows.collect()));
    }

    let reviews = pr.reviews.iter().filter_map(|review| {
        let said = match review.verdict {
            Verdict::Approved => "approved",
            Verdict::ChangesRequested => "asked for changes",
            Verdict::Commented if review.body.is_empty() => return None,
            Verdict::Commented => "commented",
        };
        let body = Some(review.body.clone()).filter(|body| !body.is_empty());
        let title = format!("{} {said}", review.author);
        Some(Row {
            icon: Some(Icon::Person),
            title,
            body,
            ..Row::default()
        })
    });
    let comments = pr
        .comments
        .iter()
        .filter(|comment| !comment.resolved)
        .map(|comment| {
            let title = match (&comment.path, comment.line) {
                (Some(path), Some(line)) => format!("{} on {path}, line {line}", comment.author),
                (Some(path), None) => format!("{} on {path}", comment.author),
                _ => comment.author.clone(),
            };
            let fix = Button::new(
                "Ask the agent to fix",
                json!(Tell::Fix {
                    comment: comment.id.clone()
                }),
            );
            let (icon, body) = (Some(Icon::Person), Some(comment.body.clone()));
            Row {
                icon,
                title,
                body,
                buttons: if open { vec![fix] } else { vec![] },
                ..Row::default()
            }
        });
    let rows: Vec<_> = reviews.chain(comments).collect();
    if !rows.is_empty() {
        views.push(View::Heading {
            text: "Reviews".to_owned(),
        });
        views.push(View::rows(rows));
    }
    if open {
        views.push(View::Input {
            placeholder: format!("Comment on #{}", pr.number),
            button: "Comment".to_owned(),
            action: json!(PrChange::Comment {
                text: String::new()
            }),
        });
    }
    views
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::SignedIn;
    use meh_proto::{
        extension::{Kept, Package},
        pr::{Check, MergeMethod, Merging, Queued},
    };

    #[test]
    fn it_says_why_github_shows_nothing_and_offers_to_sign_in_if_it_can() {
        let shows = |client: &str, its: Option<SignedIn>| {
            let account = json!({"authorize": "https://github.com/a",
                "token": "https://github.com/t", "client": client,
                "hosts": {"github.com": "Bearer"}});
            let ours = json!({"api": 3, "account": account});
            let manifest = json!({"extensions": {"tools.meh": ours}}).to_string();
            let kept = Kept::without_files(&Package::new(manifest, ""));
            let mut settings = State::default();
            settings.extensions.insert(GITHUB.to_owned(), kept);
            let its = its.map(|its| (GITHUB.parse().unwrap(), its));
            settings.accounts.extend(its);
            match not_signed_in(&settings)? {
                View::Nothing {
                    title,
                    text,
                    button,
                } => Some((title, text, button.is_some())),
                other => panic!("{other:?}"),
            }
        };
        let signed_in = SignedIn::default();
        let over = SignedIn {
            is_over: true,
            ..SignedIn::default()
        };
        assert_eq!(not_signed_in(&State::default()), None);
        assert_eq!(shows("c1", Some(signed_in.clone())), None);
        assert_eq!(shows("", Some(signed_in)), None);
        let cant = "This build of meh can't sign in.";
        let (out, expired) = ("GitHub isn't signed in", "GitHub's sign-in expired");
        for (its, title) in [(None, out), (Some(over), expired)] {
            let (said, _, has_a_button) = shows("c1", its.clone()).unwrap();
            assert_eq!((&*said, has_a_button), (title, true));
            let (said, text, has_a_button) = shows("", its).unwrap();
            assert_eq!((&*said, &*text, has_a_button), (title, cant, false));
        }
    }

    fn open() -> PrDetail {
        PrDetail {
            node: String::new(),
            number: 1,
            url: "https://github.com/acme/api/pull/1".into(),
            title: "Fix".into(),
            branch: "meh/fix".into(),
            state: PrState::Open,
            checks: vec![Check {
                name: "test".into(),
                state: CheckState::Failed,
                url: None,
            }],
            reviews: vec![],
            comments: vec![],
            mergeable: Mergeable::Yes,
            changes_requested: false,
            size: None,
            yours: false,
            head: String::new(),
            merges_by: MergeMethod::Merge,
            from: "acme/api".into(),
            merging: Merging::default(),
        }
    }

    #[test]
    fn it_says_when_a_merged_thread_goes() {
        let hour = 60 * 60 * 1000;
        assert_eq!(
            archives(Some(hour), "merging"),
            "Archives 1 hour after merging."
        );
        assert_eq!(
            archives(Some(72 * hour), "closing"),
            "Archives 3 days after closing."
        );
        assert_eq!(archives(None, "merging"), "");
    }

    fn passed() -> PrDetail {
        let mut pr = open();
        pr.checks[0].state = CheckState::Passed;
        pr.merging.into = "main".into();
        pr
    }

    fn with(change: impl FnOnce(&mut PrDetail)) -> PrDetail {
        let mut pr = passed();
        change(&mut pr);
        pr
    }

    fn queued(position: u64) -> Option<Queued> {
        let by = "maria".into();
        Some(Queued { position, by })
    }

    #[test]
    fn it_offers_only_what_github_would_do() {
        let shown = |pr: &PrDetail| {
            let views = pull_request(pr, Some(&Archiving::default()));
            serde_json::to_string(&views).unwrap()
        };
        let mut pr = open();
        let theirs = shown(&pr);
        assert!(theirs.contains("Approve") && theirs.contains("Ask the agent to fix"));
        assert!(theirs.contains("A check failed. Merge #1"));
        pr.yours = true;
        assert!(!shown(&pr).contains("Approve"));
        pr.state = PrState::Merged;
        assert!(!shown(&pr).contains("Ask the agent to fix"));
    }

    #[rustfmt::skip]
    #[test]
    fn each_status_says_what_it_is_and_offers_whats_left_to_do() {
        const FIX: &str = "*Ask the agent to fix";
        let runs = |it: &mut PrDetail| it.checks[0].state = CheckState::Running;
        let can_wait = |it: &mut PrDetail| (it.mergeable, it.merging.can_wait) = (Mergeable::Blocked, true);
        for (pr, says, details, offers) in [
            (with(|it| it.mergeable = Mergeable::Conflicts), "Conflicts with main", "The check passed.", &[FIX][..]),
            (open(), "test failed", "0 of 1 check passed.", &[FIX, "Merge"]),
            (with(|it| it.changes_requested = true), "Changes requested", "The check passed.", &[FIX, "Merge"]),
            (with(|it| (it.merging.has_queue, it.merging.dropped) = (true, Some(Dropped::ChecksFailed))), "Dropped from the merge queue", "Its checks failed there.", &[FIX, "Add to merge queue"]),
            (with(|it| it.state = PrState::Draft), "Draft", "The check passed.", &["*Mark ready for review"]),
            (with(|it| { runs(it); can_wait(it); }), "Checks are running", "0 of 1 check passed.", &["Merge when ready"]),
            (with(runs), "Checks are running", "0 of 1 check passed.", &["Merge"]),
            (with(|it| { can_wait(it); it.merging.needs_review = true; }), "Waiting for review", "The check passed.", &["Merge when ready"]),
            (with(|it| it.mergeable = Mergeable::Blocked), "Blocked by branch rules", "main asks for more than it has. The check passed.", &[]),
            (with(|it| it.mergeable = Mergeable::Unknown), "Open", "The check passed.", &["Merge"]),
            (with(|it| { runs(it); it.merging.set_by = Some("maria".into()); }), "Merges when checks pass", "maria turned on auto-merge. 0 of 1 check passed.", &["Turn off auto-merge"]),
            (with(|it| (it.merging.set_by, it.merging.needs_review) = (Some("maria".into()), true)), "Merges once it's approved", "maria turned on auto-merge. The check passed.", &["Turn off auto-merge"]),
            (with(|it| it.merging.queued = queued(2)), "2nd in the merge queue", "Added by maria. The check passed.", &["Take out of the queue"]),
            (passed(), "Ready to merge", "The check passed.", &["*Merge"]),
            (with(|it| it.merging.has_queue = true), "Ready for the merge queue", "The check passed.", &["*Add to merge queue"]),
            (with(|it| it.merging.is_behind = true), "Behind main", "It has to be up to date before it can merge. The check passed.", &["*Update branch"]),
            (with(|it| it.state = PrState::Merged), "Merged", "", &[]),
            (with(|it| it.state = PrState::Closed), "Closed", "", &[]),
        ] {
            let offered = steps(&pr).into_iter();
            let offered: Vec<_> = offered.map(|it| format!("{}{}", if it.primary { "*" } else { "" }, it.label)).collect();
            assert_eq!((headline(&pr).as_str(), &*super::details(&pr, None)), (says, details));
            assert_eq!(offered, offers, "{says}");
        }
    }

    #[test]
    fn the_overview_has_the_first_step_unless_it_goes_on_without_you() {
        let label = |pr: &PrDetail, is_running| next(pr, is_running).map(|it| it.label);
        let fix = Some("Ask the agent to fix".to_owned());
        assert_eq!(label(&open(), false), fix);
        assert_eq!(label(&open(), true), None, "it may be on it already");
        assert_eq!(label(&passed(), true).as_deref(), Some("Merge"));
        let runs = with(|it| it.checks[0].state = CheckState::Running);
        assert_eq!(label(&runs, false), None, "merging now is for the brave");
        let waits = with(|it| it.merging.queued = queued(1));
        let out = Some("Take out of the queue".to_owned());
        assert_eq!(label(&waits, false), out);
    }

    #[test]
    fn a_place_in_the_queue_is_written_as_its_said() {
        let said = [1, 2, 3, 4, 11, 12, 13, 21, 102, 111].map(nth);
        let expected = [
            "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "102nd", "111th",
        ];
        assert_eq!(said, expected);
    }

    #[test]
    fn at_a_glance_it_says_which_check_failed() {
        let check = |name: &str, state| Check {
            name: name.into(),
            state,
            url: None,
        };
        let mut pr = open();
        pr.checks = vec![
            check("linux", CheckState::Passed),
            check("windows", CheckState::Failed),
        ];
        let seen = glance(&pr);
        assert_eq!((seen.says.as_str(), seen.failed), ("#1", true));
        assert_eq!(seen.more, "windows failed");
        pr.checks.push(check("macos", CheckState::Failed));
        assert_eq!(glance(&pr).more, "2 checks failed");
        pr.state = PrState::Merged;
        assert_eq!(glance(&pr), Glance::new("#1", "Merged"));
    }

    #[test]
    fn the_agent_is_told_what_to_fix() {
        let conflicts = with(|it| it.mergeable = Mergeable::Conflicts);
        assert!(fix_it(&conflicts).starts_with("#1 has conflicts with main. Bring the branch"));
        assert!(fix_it(&open()).starts_with("These checks failed on #1:\n- test: no link"));
        let dropped = with(|it| it.merging.dropped = Some(Dropped::Unknown));
        assert!(fix_it(&dropped).starts_with("#1 dropped out of the merge queue. Find out"));
        let asked = with(|it| it.changes_requested = true);
        assert!(fix_it(&asked).starts_with("Changes were requested on #1."));
    }

    #[test]
    fn a_comment_reaches_the_agent_quoted_and_named() {
        let comment = Comment {
            id: "1".into(),
            author: "jo".into(),
            body: "Bound it?\nNothing removes entries.".into(),
            path: Some("src/refresh.rs".into()),
            line: Some(52),
            resolved: false,
        };
        let expected = "Please fix this review comment from jo on src/refresh.rs, line 52, then \
                        push:\n\n> Bound it?\n> Nothing removes entries.";
        assert_eq!(fix(&comment), expected);
    }
}
