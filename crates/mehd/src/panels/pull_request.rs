use super::{Context, Panel, plural, show};
use crate::adapter::Reply;
use meh_daemon_common::formatting::{error_string, format_sentence};
use meh_link::{
    rpc::RpcError,
    shared::{GITHUB, State},
};
use meh_proto::{
    cached::Cached,
    content::Block,
    event::{PrState, PrStatus, PullRequest as PullRequestIs},
    pr::{
        Check, CheckState, Comment, Dropped, Mergeable, PULL_REQUEST_PANEL, PrChange, PrDetail,
        PrId, Review, Verdict,
    },
    ui::{
        Button, CheckRow, EXTENSION_PAGE, Gate, Glance, PrGroup, PrRow, PullRequestView, Said,
        Shown, Standing, Tab, View,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub struct PullRequest;

const SEVERAL: &str = "Pull requests";
const WHICH: &str = "this thread has several pull requests now. Look again, then choose one";
const OPEN: &str = "Commit what's left, then open a pull request with meh's pr_open tool.";

#[derive(Default, Deserialize)]
#[serde(default)]
struct At {
    pr: Option<PrId>,
    all: bool,
}

#[derive(Deserialize)]
struct Asked {
    #[serde(default)]
    pr: Option<PrId>,
    #[serde(flatten)]
    what: Action,
}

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
        if context.local_device.worker().is_chat(context.thread)
            || context.local_device.worker().is_folder(context.thread)
            || context.local_device.uses_github().is_err()
        {
            return None;
        }
        let summary = context.local_device.worker().summary(context.thread).ok();
        let leading = summary.as_ref().and_then(|summary| summary.pr.as_ref());
        let pr = leading.and_then(|pr| context.local_device.known_pr(context.thread, pr));
        let is_running = summary.as_ref().is_some_and(|it| it.now().is_running());
        let mut all = summary.iter().flat_map(|it| it.pull_requests());
        let has_several = all.nth(1).is_some();
        let next = match &pr {
            _ if not_signed_in(&context.local_device.state()).is_some() => None,
            Some(pr) => next(pr, is_running),
            None if leading.is_some() => None,
            None => (!is_running && context.local_device.repository_of(context.thread).is_some())
                .then(|| Button::new("Open a pull request", json!(Tell::Open))),
        };
        Some(Tab {
            name: match has_several {
                true => SEVERAL.to_owned(),
                false => tab.name,
            },
            glance: pr.as_ref().map(glance),
            next,
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, RpcError> {
        Box::pin(async move {
            let has_done_it = !action.is_null();
            if has_done_it {
                perform(
                    &context,
                    serde_json::from_value(action).map_err(error_string)?,
                )
                .await?;
            }
            context
                .local_device
                .look_for_pushes(vec![context.thread])
                .await;
            let view = overview(&context).await;
            match view {
                Err(why) if has_done_it => Ok(show(View::nothing_since(
                    "That worked, but this can't be shown now",
                    format_sentence(&why.words),
                ))),
                shown => shown,
            }
        })
    }
}

fn does(pr: &PrDetail, what: impl Serialize) -> Value {
    let mut action = json!(what);
    action["pr"] = json!(pr.id());
    action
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
    let is_forced = |button: &Button| {
        !button.primary && Some(&button.does) == to_merge(pr).as_ref().map(|it| &it.does)
    };
    steps(pr).into_iter().find(|button| !is_forced(button))
}

fn steps(pr: &PrDetail) -> Vec<Button> {
    let may_merge = pr.state == PrState::Open && pr.mergeable == Mergeable::Yes;
    let merge = || may_merge.then(|| to_merge(pr)).flatten();
    let ready = || (pr.state == PrState::Draft).then(|| to_get_ready(pr));
    let fix = || Some(Button::new("Ask the agent to fix", does(pr, Tell::FixIt)).primary());
    let later = || {
        pr.merging
            .can_wait
            .then(|| to_merge_when_ready(pr))
            .flatten()
    };
    let steps = match pr.status() {
        PrStatus::Conflicts => [fix(), ready()],
        PrStatus::ChecksFail | PrStatus::ChangesRequested | PrStatus::Dropped => {
            [fix(), ready().or_else(merge)]
        }
        PrStatus::Draft => [ready().map(Button::primary), None],
        PrStatus::ChecksRun | PrStatus::InReview | PrStatus::Blocked => {
            [later().or_else(merge), None]
        }
        PrStatus::Open => [to_merge(pr), None],
        PrStatus::MergesItself => [Some(to_not_merge(pr, "Turn off auto-merge")), None],
        PrStatus::Queued => [Some(to_not_merge(pr, "Take out of the queue")), None],
        PrStatus::Ready => [to_merge(pr).map(Button::primary), None],
        PrStatus::Behind => {
            let update = Button::new("Update branch", does(pr, PrChange::UpdateBranch));
            [Some(update.primary()), None]
        }
        PrStatus::Merged | PrStatus::Closed => [None, None],
    };
    steps.into_iter().flatten().collect()
}

fn to_get_ready(pr: &PrDetail) -> Button {
    Button::new("Mark ready for review", does(pr, PrChange::Ready))
}

fn seen(pr: &PrDetail) -> Option<String> {
    (!pr.head.is_empty()).then(|| pr.head.clone())
}

fn to_merge(pr: &PrDetail) -> Option<Button> {
    let merges = PrChange::Merge {
        seen: Some(seen(pr)?),
    };
    let but = match pr.status() {
        PrStatus::ChecksFail if pr.has_failed() => "A check failed. ",
        PrStatus::ChecksFail => "Checks were cancelled. ",
        _ => "",
    };
    let (label, question) = match pr.merging.has_queue {
        true => (
            "Add to merge queue",
            format!("{but}Add #{} to the merge queue?", pr.number),
        ),
        false => (
            match pr.status().needs_a_fix() {
                true => "Merge anyway",
                false => pr.merges_by.label(),
            },
            format!("{but}Merge #{} into {}?", pr.number, pr.goes_into()),
        ),
    };
    Some(Button::new(label, does(pr, merges)).confirm(question))
}

fn to_merge_when_ready(pr: &PrDetail) -> Option<Button> {
    let merges = PrChange::MergeWhenReady {
        seen: Some(seen(pr)?),
    };
    let into = pr.goes_into();
    let question = format!("Merge #{} into {into} once GitHub allows it?", pr.number);
    Some(Button::new("Merge when ready", does(pr, merges)).confirm(question))
}

fn to_not_merge(pr: &PrDetail, label: &str) -> Button {
    Button::new(label, does(pr, PrChange::DontMerge))
}

async fn perform(context: &Context<'_>, asked: Asked) -> Result<(), RpcError> {
    let Context {
        local_device,
        thread,
        device,
        ..
    } = *context;
    let which = || {
        let summary = local_device
            .worker()
            .summary(thread)
            .map_err(error_string)?;
        let mut its = summary.pull_requests();
        let pr = match (&asked.pr, its.next(), its.next()) {
            (Some(id), ..) => summary.pull_request(id),
            (None, one, None) => one,
            (None, ..) => return Err(RpcError::from(WHICH)),
        };
        let pr = pr.ok_or("this thread has no such pull request")?;
        let id = pr.id().ok_or("this thread has no such pull request")?;
        Ok((id, local_device.known_pr(thread, pr)))
    };
    let known = || {
        let (_, known) = which()?;
        known.ok_or_else(|| RpcError::from("this thread has no pull request"))
    };
    let text = match asked.what {
        Action::Change(change) => {
            return local_device
                .change_pr(thread, which()?.0, change)
                .await
                .map(drop);
        }
        Action::Tell(Tell::Open) => OPEN.to_owned(),
        Action::Tell(Tell::Fix { ref comment }) => {
            let pr = known()?;
            let found = pr.comments.iter().find(|its| its.id == *comment);
            fix(&pr, found.ok_or("that comment is gone")?)
        }
        Action::Tell(Tell::FixIt) => fix_it(&known()?).ok_or("there's nothing left to fix")?,
    };
    let sent = local_device
        .worker()
        .send(thread, vec![Block::text(text)], device);
    sent.await.map_err(error_string)?;
    Ok(())
}

fn fix_it(pr: &PrDetail) -> Option<String> {
    let all = pr.needs_fixed().into_iter().filter_map(|status| {
        let how = status.how_to_fix()?;
        let what = match status {
            PrStatus::Conflicts => pr.says_it_conflicts(),
            PrStatus::ChecksFail => which_checks_failed(pr),
            PrStatus::ChangesRequested => format!("Changes were requested on #{}.", pr.number),
            PrStatus::Dropped => pr.says_it_dropped(),
            status => format!("#{}: {}.", pr.number, status.words()),
        };
        Some(format!("{what} {how}"))
    });
    let all: Vec<_> = all.collect();
    (!all.is_empty()).then(|| all.join("\n\n"))
}

fn which_checks_failed(pr: &PrDetail) -> String {
    let failed = pr.checks.iter();
    let failed = failed.filter(|check| check.state == CheckState::Failed);
    let list = failed.map(|check| {
        let url = check.url.as_deref().unwrap_or("no link");
        let how = if check.was_cancelled {
            " (cancelled)"
        } else {
            ""
        };
        format!("- {}{how}: {url}", check.name)
    });
    let list = list.collect::<Vec<_>>().join("\n");
    let how = match pr.has_failed() {
        true => "failed",
        false => "were cancelled",
    };
    let number = pr.number;
    format!("These checks {how} on #{number}:\n{list}\n\nFind out why.")
}

fn fix(pr: &PrDetail, comment: &Comment) -> String {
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
        "Please fix this review comment on #{} from {}{place}, then push:\n\n{}",
        pr.number,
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
    let title = match has_expired {
        true => "GitHub's sign-in expired",
        false => "GitHub isn't signed in",
    };
    let its_page = format!("{EXTENSION_PAGE}{GITHUB}");
    let can_sign_in = kept.account().is_some_and(|its| its.can_sign_in());
    Some(match can_sign_in {
        true => View::Nothing {
            title: title.into(),
            text: String::new(),
            button: Some(Button::link("Sign in", its_page)),
        },
        false => View::nothing_since(title, "This build of meh can't sign in."),
    })
}

async fn overview(context: &Context<'_>) -> Result<Shown, RpcError> {
    let Context {
        local_device,
        thread,
        at,
        ..
    } = context;
    local_device.uses_github()?;
    if let Some(view) = not_signed_in(&local_device.state()) {
        return Ok(show(view));
    }
    let summary = local_device
        .worker()
        .summary(*thread)
        .map_err(error_string)?;
    let all: Vec<_> = summary.pull_requests().collect();
    let looks_at = At::deserialize(at).unwrap_or_default();
    let chosen = looks_at.pr.and_then(|id| summary.pull_request(&id));
    let pr = match (chosen, all.as_slice()) {
        (_, []) => {
            return Ok(show(View::nothing("No pull request yet")));
        }
        (Some(pr), _) => pr,
        (None, [_, _, ..]) if looks_at.all => {
            return Ok(show(listed(&all, &local_device.known_prs(*thread))));
        }
        (None, [leading, ..]) => leading,
    };
    let id = pr.id().ok_or("this thread has no such pull request")?;
    let Cached {
        is: pr, trouble, ..
    } = local_device.read_pr(*thread, id).await?;
    let after_ms = local_device.archives_after(*thread).await?;
    let view = PullRequestView {
        trouble,
        ..pull_request(&pr, after_ms)
    };
    Ok(show(View::PullRequest(Box::new(view))))
}

fn listed(all: &[&PullRequestIs], known: &[PrDetail]) -> View {
    type Some<'a> = Vec<&'a PullRequestIs>;
    let (open, done): (Some<'_>, Some<'_>) = all.iter().copied().partition(|pr| pr.is_open());
    let count = |state: PrState| done.iter().filter(|pr| pr.state == state).count();
    let merged = (count(PrState::Merged), "merged");
    let closed = (count(PrState::Closed), "closed");
    let how = [merged, closed].into_iter().filter(|(count, _)| *count > 0);
    let how: Vec<_> = how.map(|(count, how)| format!("{count} {how}")).collect();
    let title_of = |pr: &PullRequestIs| {
        let mut known = known.iter();
        let known = known.find(|known| known.short().is_the_same_as(pr));
        known.map_or_else(|| pr.title.clone(), |known| known.title.clone())
    };
    let rows = |some: Some<'_>| {
        let row = |pr: &PullRequestIs| PrRow {
            is: PullRequestIs {
                title: title_of(pr),
                ..pr.clone()
            },
            open: json!({ "pr": pr.id() }),
        };
        some.into_iter().map(row).collect()
    };
    let groups = [
        PrGroup {
            name: "Open".to_owned(),
            is_folded: false,
            rows: rows(open.clone()),
        },
        PrGroup {
            name: how.join(", "),
            is_folded: !open.is_empty(),
            rows: rows(done),
        },
    ];
    let groups = groups.into_iter().filter(|group| !group.rows.is_empty());
    View::PullRequests {
        groups: groups.collect(),
    }
}

fn archives(after_ms: Option<u64>) -> Option<String> {
    const HOUR: u64 = 60 * 60 * 1000;
    let after = after_ms?;
    let after = match after / HOUR {
        0 => "shortly".to_owned(),
        hours if hours % 24 == 0 => plural(hours as usize / 24, "day"),
        hours => plural(hours as usize, "hour"),
    };
    Some(format!("Archives {after} after"))
}

fn headline(pr: &PrDetail) -> String {
    let status = pr.status();
    match status {
        PrStatus::Conflicts => format!("Conflicts with {}", pr.goes_into()),
        PrStatus::ChecksFail => match pr.failed_checks().as_slice() {
            [] => "Checks were cancelled".into(),
            [name] => format!("{name} failed"),
            failed => format!("{} failed", plural(failed.len(), "check")),
        },
        PrStatus::MergesItself if pr.merging.needs_review => "Merges once it's approved".into(),
        PrStatus::MergesItself if pr.some_still_run() => "Merges when checks pass".into(),
        PrStatus::Queued => match pr.merging.queued.as_ref().map_or(0, |it| it.position) {
            0 => status.words().into(),
            position => format!("{} in the merge queue", nth(position)),
        },
        PrStatus::Ready if pr.merging.has_queue => "Ready for the merge queue".into(),
        PrStatus::Behind => format!("Behind {}", pr.goes_into()),
        _ => status.words().into(),
    }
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

fn note(pr: &PrDetail) -> String {
    let merging = &pr.merging;
    let note = match pr.status() {
        PrStatus::Queued => Some(headline(pr)),
        PrStatus::MergesItself => {
            let who = merging.set_by.as_ref();
            who.map(|who| format!("{who} turned on auto-merge"))
        }
        PrStatus::Dropped => merging.dropped.and_then(Dropped::why).map(format_sentence),
        _ => None,
    };
    note.unwrap_or_default()
}

fn gates(pr: &PrDetail, after_ms: Option<u64>) -> Vec<Gate> {
    let into = pr.goes_into();
    let ended = |name: &str, stands, or: String| {
        let checks = (!pr.checks.is_empty()).then(|| about_the_checks(pr));
        let how = Gate::new(name, stands, archives(after_ms).unwrap_or(or));
        [Some(how), checks].into_iter().flatten().collect()
    };
    match pr.state {
        PrState::Merged => ended("Merged", Standing::Passed, format!("Into {into}")),
        PrState::Closed => ended("Closed", Standing::Nothing, "Not merged".into()),
        PrState::Open | PrState::Draft => {
            vec![
                about_the_checks(pr),
                about_the_reviews(pr),
                about_the_branch(pr),
            ]
        }
    }
}

fn about_the_checks(pr: &PrDetail) -> Gate {
    let of = |state| -> Vec<&Check> {
        let checks = pr.checks.iter();
        checks.filter(|check| check.state == state).collect()
    };
    let [failed, running, passed, skipped] = [
        CheckState::Failed,
        CheckState::Running,
        CheckState::Passed,
        CheckState::Skipped,
    ]
    .map(of);
    let all = failed.len() + running.len() + passed.len();
    let passes = format!("{} passed", passed.len());
    let skips = format!("{} skipped", skipped.len());
    let (stands, says) = match (failed.len(), running.len(), all) {
        (0, 0, 0) if skipped.is_empty() => (Standing::Nothing, "None".to_owned()),
        (0, 0, 0) => (Standing::Nothing, skips.clone()),
        (0, 0, _) => (Standing::Passed, passes.clone()),
        (0, _, _) => (
            Standing::Running,
            format!("{} of {all} passed", passed.len()),
        ),
        (cancelled, ..) if pr.failed_checks().is_empty() => {
            (Standing::Failed, format!("{cancelled} of {all} cancelled"))
        }
        _ => {
            let failed = pr.failed_checks().len();
            (Standing::Failed, format!("{failed} of {all} failed"))
        }
    };
    let rest_says = match (passed.len(), skipped.len()) {
        (_, 0) => passes,
        (0, _) => skips,
        _ => format!("{passes}, {skips}"),
    };
    let row = |check: &Check| CheckRow {
        name: check.name.clone(),
        stands: check.state.into(),
        took_ms: check.took_ms,
        url: check.url.clone(),
    };
    let rows = |some: [Vec<&Check>; 2]| some.into_iter().flatten().map(row).collect();
    Gate {
        is_open: stands == Standing::Failed && pr.is_open(),
        first: rows([failed, running]),
        rest: rows([passed, skipped]),
        rest_says,
        ..Gate::new("Checks", stands, says)
    }
}

fn about_the_reviews(pr: &PrDetail) -> Gate {
    let by = |verdict| {
        let its = pr.reviews.iter().filter(|review| review.verdict == verdict);
        let names: Vec<_> = its.map(|review| review.author.as_str()).collect();
        (!names.is_empty()).then(|| names.join(" and "))
    };
    let approved = by(Verdict::Approved);
    let (stands, says) = match approved {
        _ if pr.changes_requested => {
            let who = by(Verdict::ChangesRequested);
            let who = who.unwrap_or_else(|| "Somebody".to_owned());
            (Standing::Failed, format!("{who} asked for changes"))
        }
        Some(who) if pr.merging.needs_review => {
            (Standing::Waits, format!("{who} approved, needs another"))
        }
        Some(who) => (Standing::Passed, format!("{who} approved")),
        None if pr.merging.needs_review => (Standing::Waits, "Waiting for one".to_owned()),
        None => (Standing::Nothing, "None yet".to_owned()),
    };
    Gate::new("Review", stands, says)
}

fn about_the_branch(pr: &PrDetail) -> Gate {
    let into = pr.goes_into();
    let (stands, says) = match pr.mergeable {
        _ if pr.has_conflicts() => (Standing::Failed, format!("Conflicts with {into}")),
        _ if pr.status() == PrStatus::Dropped => {
            (Standing::Failed, "Dropped from the merge queue".to_owned())
        }
        Mergeable::Unknown => (Standing::Running, format!("Comparing with {into}")),
        _ if pr.merging.is_behind => (Standing::Nothing, format!("Behind {into}")),
        _ if pr.status() == PrStatus::Blocked => {
            (Standing::Nothing, format!("Blocked by {into}'s rules"))
        }
        _ => (Standing::Passed, format!("No conflicts with {into}")),
    };
    Gate::new("Branch", stands, says)
}

fn said_in_review(review: &Review) -> Option<Said> {
    let about = match review.verdict {
        Verdict::Approved => "approved",
        Verdict::ChangesRequested => "asked for changes",
        Verdict::Commented => "",
    };
    (!review.body.is_empty()).then(|| Said {
        id: review.id.clone(),
        author: review.author.clone(),
        about: about.to_owned(),
        body: review.body.clone(),
        fix: None,
    })
}

fn said(pr: &PrDetail, comment: &Comment) -> Said {
    let about = match (&comment.path, comment.line) {
        (Some(path), Some(line)) => format!("{path}:{line}"),
        (Some(path), None) => path.clone(),
        (None, _) => String::new(),
    };
    let fix = Tell::Fix {
        comment: comment.id.clone(),
    };
    Said {
        id: comment.id.clone(),
        author: comment.author.clone(),
        about,
        body: comment.body.clone(),
        fix: Some(Button::new("Fix", does(pr, fix))),
    }
}

fn pull_request(pr: &PrDetail, after_ms: Option<u64>) -> PullRequestView {
    let mut buttons = steps(pr);
    if let Some(seen) = seen(pr).filter(|_| pr.state == PrState::Open && !pr.yours) {
        let approves = PrChange::Approve { seen: Some(seen) };
        buttons.push(Button::new("Approve", does(pr, approves)));
    }
    let comments = || {
        let reviews = pr.reviews.iter().filter_map(said_in_review);
        let comments = pr.comments.iter().filter(|it| !it.resolved);
        let comments = comments.map(|comment| said(pr, comment));
        reviews.chain(comments).collect()
    };
    let to_comment = PrChange::Comment {
        text: String::new(),
    };
    PullRequestView {
        is: pr.short(),
        title: pr.title.clone(),
        size: pr.size,
        trouble: None,
        gates: gates(pr, after_ms),
        buttons,
        note: note(pr),
        comments: pr.is_open().then(comments).unwrap_or_default(),
        to_comment: pr.is_open().then(|| does(pr, to_comment)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::SignedIn;
    use meh_proto::{
        extension::{InstalledExtension, Package},
        pr::{Check, MergeMethod, Merging, Queued},
        ui::Does,
    };

    #[test]
    fn it_says_why_github_shows_nothing_and_offers_to_sign_in_if_it_can() {
        let shows = |client: &str, its: Option<SignedIn>| {
            let account = json!({"authorize": "https://github.com/a",
                "token": "https://github.com/t", "client": client,
                "hosts": {"github.com": "Bearer"}});
            let ours = json!({"api": 11, "account": account});
            let manifest = json!({"extensions": {"tools.meh": ours}}).to_string();
            let kept = InstalledExtension::without_files(&Package::new(manifest, ""));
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
                took_ms: None,
                was_cancelled: false,
            }],
            reviews: vec![],
            comments: vec![],
            mergeable: Mergeable::Yes,
            changes_requested: false,
            size: None,
            yours: false,
            head: "a1b2".into(),
            merges_by: MergeMethod::Merge,
            from: "acme/api".into(),
            merging: Merging::default(),
        }
    }

    fn says(gates: &[Gate]) -> Vec<(Standing, String)> {
        let says = |it: &Gate| (it.stands, format!("{}: {}", it.name, it.says));
        gates.iter().map(says).collect()
    }

    #[test]
    fn once_its_over_theres_only_when_the_thread_goes_and_its_checks() {
        let hour = 60 * 60 * 1000;
        let shown = |state, after_ms| {
            let shown = pull_request(&with(|it| it.state = state), after_ms);
            assert!(shown.buttons.is_empty() && shown.comments.is_empty());
            assert_eq!(shown.to_comment, None);
            says(&shown.gates)
        };
        let checks = (Standing::Passed, "Checks: 1 passed".to_owned());
        for (state, after_ms, stands, first) in [
            (
                PrState::Merged,
                Some(hour),
                Standing::Passed,
                "Merged: Archives 1 hour after",
            ),
            (PrState::Merged, None, Standing::Passed, "Merged: Into main"),
            (
                PrState::Closed,
                Some(3 * 24 * hour),
                Standing::Nothing,
                "Closed: Archives 3 days after",
            ),
            (
                PrState::Closed,
                None,
                Standing::Nothing,
                "Closed: Not merged",
            ),
        ] {
            assert_eq!(
                shown(state, after_ms),
                [(stands, first.to_owned()), checks.clone()]
            );
        }
        let failed =
            with(|it| (it.state, it.checks[0].state) = (PrState::Merged, CheckState::Failed));
        assert!(!gates(&failed, None)[1].is_open, "nothing's left to fix");
        assert!(about_the_checks(&open()).is_open);
        let without = with(|it| (it.state, it.checks) = (PrState::Merged, vec![]));
        assert_eq!(gates(&without, None).len(), 1);
    }

    #[test]
    fn checks_that_need_a_look_come_first_and_the_rest_are_one_line() {
        use CheckState::{Failed, Passed, Running, Skipped};
        let of = |states: &[CheckState]| {
            let check = |(at, state): (usize, &CheckState)| Check {
                name: at.to_string(),
                state: *state,
                url: None,
                took_ms: None,
                was_cancelled: false,
            };
            let checks = states.iter().enumerate().map(check).collect();
            about_the_checks(&with(|it| it.checks = checks))
        };
        let names = |rows: &[CheckRow]| rows.iter().map(|it| it.name.as_str()).collect::<String>();
        for (states, stands, says, first, rest, rest_says) in [
            (
                &[Passed, Running, Skipped, Failed, Passed][..],
                Standing::Failed,
                "1 of 4 failed",
                "31",
                "042",
                "2 passed, 1 skipped",
            ),
            (
                &[Passed, Running],
                Standing::Running,
                "1 of 2 passed",
                "1",
                "0",
                "1 passed",
            ),
            (
                &[Passed, Skipped],
                Standing::Passed,
                "1 passed",
                "",
                "01",
                "1 passed, 1 skipped",
            ),
            (
                &[Skipped],
                Standing::Nothing,
                "1 skipped",
                "",
                "0",
                "1 skipped",
            ),
            (&[], Standing::Nothing, "None", "", "", "0 passed"),
        ] {
            let gate = of(states);
            assert_eq!((gate.stands, &*gate.says), (stands, says));
            assert_eq!((&*names(&gate.first), &*names(&gate.rest)), (first, rest));
            assert_eq!(gate.rest_says, rest_says);
        }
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
        let shown = |pr: &PrDetail| serde_json::to_string(&pull_request(pr, None)).unwrap();
        let mut pr = open();
        let theirs = shown(&pr);
        assert!(theirs.contains("Approve") && theirs.contains("Ask the agent to fix"));
        assert!(theirs.contains("A check failed. Merge #1"));
        pr.yours = true;
        assert!(!shown(&pr).contains("Approve"));
        pr.state = PrState::Merged;
        assert!(!shown(&pr).contains("Ask the agent to fix"));
    }

    #[test]
    fn what_merges_or_approves_names_the_commit_it_was_drawn_for() {
        let pr = passed();
        let names_it = |button: &Button| match &button.does {
            Does::Action(action) => action["seen"] == "a1b2",
            Does::Link(_) | Does::Prompt(_) | Does::Destination(_) => false,
        };
        assert!(
            [to_merge(&pr), to_merge_when_ready(&pr)]
                .iter()
                .flatten()
                .filter(|it| names_it(it))
                .count()
                == 2
        );
        assert!(next(&pr, false).is_some_and(|it| names_it(&it)));
        let all = pull_request(&pr, None).buttons;
        let approves = all.iter().find(|it| it.label == "Approve");
        assert!(approves.is_some_and(names_it));

        let saved_without_one = with(|it| it.head = String::new());
        assert_eq!(next(&saved_without_one, false), None);
        assert_eq!(pull_request(&saved_without_one, None).buttons, []);
    }

    #[test]
    fn what_was_said_is_there_until_its_resolved() {
        let comment = |id: &str, path: Option<&str>, resolved| Comment {
            id: id.into(),
            author: "jo".into(),
            body: "Bound it?".into(),
            path: path.map(str::to_owned),
            line: path.map(|_| 52),
            resolved,
        };
        let review = |id: &str, body: &str| Review {
            id: id.into(),
            author: "maria".into(),
            verdict: Verdict::ChangesRequested,
            body: body.into(),
        };
        let pr = with(|it| {
            it.reviews = vec![review("r1", "Nearly"), review("r2", "")];
            it.comments = vec![
                comment("c1", Some("a.rs"), false),
                comment("c2", Some("a.rs"), true),
                comment("c3", None, false),
            ];
        });
        let said = pull_request(&pr, None).comments;
        let said: Vec<_> = said
            .iter()
            .map(|it| (&*it.id, &*it.about, it.fix.is_some()))
            .collect();
        assert_eq!(
            said,
            [
                ("r1", "asked for changes", false),
                ("c1", "a.rs:52", true),
                ("c3", "", true)
            ]
        );
    }

    #[rustfmt::skip]
    #[test]
    fn each_status_says_whats_in_the_way_and_offers_whats_left_to_do() {
        use Standing::{Failed, Nothing, Passed, Running, Waits};
        const FIX: &str = "*Ask the agent to fix";
        const MERGE: &str = "Merge anyway";
        let runs = |it: &mut PrDetail| it.checks[0].state = CheckState::Running;
        let can_wait = |it: &mut PrDetail| (it.mergeable, it.merging.can_wait) = (Mergeable::Blocked, true);
        let review = |it: &mut PrDetail, verdict| it.reviews = vec![Review { id: "1".into(), author: "maria".into(), verdict, body: String::new() }];
        let tests = (Passed, "1 passed");
        let none = (Nothing, "None yet");
        let clean = (Passed, "No conflicts with main");
        let waits = (Waits, "Waiting for one");
        for (pr, status, [checks, reviews, branch], note, offers) in [
            (with(|it| it.mergeable = Mergeable::Conflicts), "Conflicts with main", [tests, none, (Failed, "Conflicts with main")], "", &[FIX][..]),
            (with(|it| it.checks[0].state = CheckState::Failed), "test failed", [(Failed, "1 of 1 failed"), none, clean], "", &[FIX, MERGE]),
            (with(|it| { it.changes_requested = true; review(it, Verdict::ChangesRequested); }), "Changes requested", [tests, (Failed, "maria asked for changes"), clean], "", &[FIX, MERGE]),
            (with(|it| (it.merging.has_queue, it.merging.dropped) = (true, Some(Dropped::ChecksFailed))), "Dropped from the merge queue", [tests, none, (Failed, "Dropped from the merge queue")], "Its checks failed there.", &[FIX, "Add to merge queue"]),
            (with(|it| it.state = PrState::Draft), "Draft", [tests, none, clean], "", &["*Mark ready for review"]),
            (with(|it| { runs(it); can_wait(it); }), "Checks are running", [(Running, "0 of 1 passed"), none, clean], "", &["Merge when ready"]),
            (with(runs), "Checks are running", [(Running, "0 of 1 passed"), none, clean], "", &["Merge"]),
            (with(|it| { can_wait(it); it.merging.needs_review = true; }), "Waiting for review", [tests, waits, clean], "", &["Merge when ready"]),
            (with(|it| { can_wait(it); it.merging.needs_review = true; review(it, Verdict::Approved); }), "Waiting for review", [tests, (Waits, "maria approved, needs another"), clean], "", &["Merge when ready"]),
            (with(|it| it.mergeable = Mergeable::Blocked), "Blocked by branch rules", [tests, none, (Nothing, "Blocked by main's rules")], "", &[]),
            (with(|it| it.mergeable = Mergeable::Unknown), "Open", [tests, none, (Running, "Comparing with main")], "", &["Merge"]),
            (with(|it| { runs(it); it.merging.set_by = Some("maria".into()); }), "Merges when checks pass", [(Running, "0 of 1 passed"), none, clean], "maria turned on auto-merge", &["Turn off auto-merge"]),
            (with(|it| (it.merging.set_by, it.merging.needs_review) = (Some("maria".into()), true)), "Merges once it's approved", [tests, waits, clean], "maria turned on auto-merge", &["Turn off auto-merge"]),
            (with(|it| it.merging.queued = queued(2)), "2nd in the merge queue", [tests, none, clean], "2nd in the merge queue", &["Take out of the queue"]),
            (with(|it| review(it, Verdict::Approved)), "Ready to merge", [tests, (Passed, "maria approved"), clean], "", &["*Merge"]),
            (with(|it| it.merging.has_queue = true), "Ready for the merge queue", [tests, none, clean], "", &["*Add to merge queue"]),
            (with(|it| it.merging.is_behind = true), "Behind main", [tests, none, (Nothing, "Behind main")], "", &["*Update branch"]),
        ] {
            let shown = pull_request(&PrDetail { yours: true, ..pr.clone() }, None);
            let offered: Vec<_> = shown.buttons.iter().map(|it| format!("{}{}", if it.primary { "*" } else { "" }, it.label)).collect();
            let stand: Vec<_> = shown.gates.iter().map(|it| (it.stands, &*it.says)).collect();
            assert_eq!((headline(&pr).as_str(), &*shown.note), (status, note));
            assert_eq!(stand, [checks, reviews, branch], "{status}");
            assert_eq!(offered, offers, "{status}");
        }
        assert_eq!(headline(&with(|it| it.state = PrState::Merged)), "Merged");
        assert_eq!(headline(&with(|it| it.state = PrState::Closed)), "Closed");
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
            took_ms: None,
            was_cancelled: false,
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
        pr.checks[2].was_cancelled = true;
        assert_eq!(glance(&pr).more, "windows failed");
        assert_eq!(about_the_checks(&pr).says, "1 of 3 failed");
        for check in &mut pr.checks {
            check.was_cancelled = check.state == CheckState::Failed;
        }
        assert_eq!(glance(&pr).more, "Checks were cancelled");
        assert_eq!(about_the_checks(&pr).says, "2 of 3 cancelled");
        assert!(asks(&pr).starts_with("These checks were cancelled on #1:"));
        pr.state = PrState::Merged;
        assert_eq!(glance(&pr), Glance::new("#1", "Merged"));
    }

    fn asks(pr: &PrDetail) -> String {
        fix_it(pr).unwrap()
    }

    #[test]
    fn the_agent_is_told_what_to_fix() {
        let conflicts = with(|it| it.mergeable = Mergeable::Conflicts);
        assert!(asks(&conflicts).starts_with("#1 has conflicts with main. Bring the branch"));
        assert!(asks(&open()).starts_with("These checks failed on #1:\n- test: no link"));
        let dropped = with(|it| it.merging.dropped = Some(Dropped::Unknown));
        assert!(asks(&dropped).starts_with("#1 dropped out of the merge queue. Find out"));
        let asked = with(|it| it.changes_requested = true);
        assert!(asks(&asked).starts_with("Changes were requested on #1."));
        let several = PrDetail {
            mergeable: Mergeable::Conflicts,
            changes_requested: true,
            ..open()
        };
        let says = asks(&several);
        for wrong in [
            "has conflicts",
            "These checks failed",
            "Changes were requested",
        ] {
            assert!(says.contains(wrong), "{says}");
        }
        assert_eq!(fix_it(&passed()), None);
        let merged = PrDetail {
            state: PrState::Merged,
            ..several
        };
        assert_eq!(fix_it(&merged), None);
        let mut both = open();
        both.merging.dropped = Some(Dropped::ChecksFailed);
        let says = asks(&both);
        assert!(
            says.contains("These checks failed") && says.contains("dropped out"),
            "{says}"
        );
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
        let expected = "Please fix this review comment on #1 from jo on src/refresh.rs, line 52, then \
                        push:\n\n> Bound it?\n> Nothing removes entries.";
        assert_eq!(fix(&open(), &comment), expected);
    }
}
