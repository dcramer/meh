use crate::{
    formatting::{ago, all, bytes, count},
    project_name,
    questions::PUSH_FIRST,
};
use meh_link::{
    api::{
        Index,
        artifacts::ArtifactDisposition,
        threads::{
            ArchivedThread, DeleteThreads, DeleteThreadsWithArtifacts, ExpireThreads, First,
            LeftAlone, ListArchived, PutAwayAs,
        },
    },
    shared::Project,
};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::{BTreeMap, BTreeSet};

const WORTH_SAYING: u64 = 1_000_000;

pub const WHICH: [PutAwayAs; 2] = [PutAwayAs::Archived, PutAwayAs::Expired];
pub const ORDERS: [First; 2] = [First::Biggest, First::Oldest];

pub fn name(which: PutAwayAs) -> &'static str {
    match which {
        PutAwayAs::Archived => "Archived",
        PutAwayAs::Expired => "Expired",
    }
}

pub fn order(first: First) -> &'static str {
    match first {
        First::Biggest => "Biggest first",
        First::Oldest => "Oldest first",
    }
}

pub fn says_none(which: PutAwayAs) -> &'static str {
    match which {
        PutAwayAs::Archived => "No archived threads",
        PutAwayAs::Expired => "No expired threads",
    }
}

pub fn about(index: &Index, its: &ArchivedThread, now_ms: u64) -> String {
    let project = project_name(index, its.target);
    match its.expired_at_ms {
        Some(at_ms) => format!("{project}, expired {}", ago(at_ms, now_ms)),
        None => format!("{project}, archived {}", ago(its.archived_at_ms, now_ms)),
    }
}

fn one_or_more(is_one: bool, what: &str) -> String {
    match what {
        _ if is_one => what.to_owned(),
        "branch" => "branches".to_owned(),
        _ => format!("{what}s"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asks {
    pub title: String,
    pub text: String,
    pub button: String,
}

#[derive(Clone, Debug)]
pub struct Managed {
    pub shows: ListArchived,
    picked: BTreeMap<ThreadId, ArchivedThread>,
}

impl Managed {
    pub fn on(device: DeviceId) -> Self {
        Self {
            shows: ListArchived {
                device,
                which: PutAwayAs::default(),
                first: First::default(),
                words: String::new(),
                knows_spaces: true,
                knows_chats: true,
            },
            picked: BTreeMap::new(),
        }
    }

    pub fn turns_to(&mut self, which: PutAwayAs) {
        if self.shows.which != which {
            self.shows.which = which;
            self.picked.clear();
        }
    }

    pub fn is_picked(&self, thread: ThreadId) -> bool {
        self.picked.contains_key(&thread)
    }

    pub fn picks(&mut self, its: &ArchivedThread) {
        let has_room = self.picked.len() < ExpireThreads::MOST_THREADS;
        if self.picked.remove(&its.thread).is_none() && has_room {
            self.picked.insert(its.thread, its.clone());
        }
    }

    pub fn keeps_only(&mut self, shown: &[ArchivedThread]) {
        let shown = shown.iter().filter_map(|now| {
            let was = self.picked.get(&now.thread)?;
            let is_as_seen = was.archived_at_ms == now.archived_at_ms;
            is_as_seen.then(|| (now.thread, now.clone()))
        });
        self.picked = shown.collect();
    }

    pub fn went(&mut self, asked: &BTreeMap<ThreadId, u64>, left: &LeftAlone) {
        self.picked
            .retain(|id, _| !asked.contains_key(id) || left.why.contains_key(id));
    }

    pub fn has_picked(&self) -> bool {
        !self.picked.is_empty()
    }

    pub fn says(&self) -> Option<String> {
        let threads = count(self.picked.len() as u64, "thread");
        self.has_picked().then(|| match self.frees() {
            Some(freed) => format!("{threads}, {freed}"),
            None => threads,
        })
    }

    pub fn expires(&self) -> ExpireThreads {
        ExpireThreads {
            device: self.shows.device,
            archived_at_ms: self.as_they_were(),
        }
    }

    pub fn deletes(&self) -> DeleteThreads {
        DeleteThreads {
            device: self.shows.device,
            archived_at_ms: self.as_they_were(),
        }
    }

    pub fn deletes_with_artifacts(
        &self,
        disposition: ArtifactDisposition,
        expected_artifacts: BTreeSet<meh_proto::id::ArtifactId>,
    ) -> DeleteThreadsWithArtifacts {
        DeleteThreadsWithArtifacts {
            device: self.shows.device,
            archived_at_ms: self.as_they_were(),
            disposition,
            expected_artifacts,
        }
    }

    pub fn asks_to_expire(&self, index: &Index) -> Asks {
        let is_one = self.is_one();
        let mut stays = vec![one_or_more(is_one, "conversation")];
        if self.have_branches(index) {
            stays.push(one_or_more(is_one, "branch"));
        }
        if self.have_folders(index) {
            stays.push(one_or_more(is_one, "project folder"));
        }
        let stay = if stays.len() == 1 && is_one {
            "stays"
        } else {
            "stay"
        };
        let what = format!("The {} {stay}", all(&stays));
        let uncommitted = match self.have_branches(index) {
            true => ", uncommitted changes too",
            false => "",
        };
        let freed = self.frees_in_words();
        Asks {
            title: format!("Expire {}?", self.named()),
            text: format!("{what}. Everything else is deleted for good{uncommitted}.{freed}"),
            button: format!("Expire {}", self.counted()),
        }
    }

    pub fn asks_to_delete(&self, index: &Index) -> Asks {
        let is_one = self.is_one();
        let all = self.picked.values().flat_map(|its| &its.below);
        let below: BTreeSet<_> = all.filter(|id| !self.is_picked(**id)).collect();
        let below = below.len() as u64;
        let have_branches = self.have_branches(index);
        let have_folders = self.have_folders(index);
        let have_more = self.shows.which == PutAwayAs::Archived || below > 0;
        let have_more = have_more && (have_branches || self.have_chats());
        let and = if have_more { "," } else { " and" };
        let mut what = match (is_one, below) {
            (true, 0) => "Its conversation".to_owned(),
            (false, 0) => "Their conversations".to_owned(),
            (true, 1) => format!("This thread{and} its subthread"),
            (true, _) => format!("This thread{and} its {}", count(below, "subthread")),
            (false, 1) => format!("These threads{and} their subthread"),
            (false, _) => format!("These threads{and} their {}", count(below, "subthread")),
        };
        if have_more && have_branches {
            what.push_str(" and any uncommitted changes");
        } else if have_more {
            what.push_str(" and all files");
        }
        let device = index.device(self.shows.device);
        let when = match device.is_online() {
            true => String::new(),
            false => {
                let name = index.state.device_name(self.shows.device);
                format!(", once {name} is back online")
            }
        };
        let have_sandboxes = self.picked.values().any(|its| its.has_a_sandbox);
        let branches = match (have_branches, is_one && below == 0) {
            (false, _) => String::new(),
            (true, _) if have_sandboxes => format!(" {PUSH_FIRST}"),
            (true, true) => " Its branch stays in the repository.".to_owned(),
            (true, false) => " Their branches stay in the repository.".to_owned(),
        };
        let folders = match (have_folders, is_one && below == 0) {
            (false, _) => "",
            (true, true) => " Its project folder is kept.",
            (true, false) => " Their project folders are kept.",
        };
        let freed = match below {
            0 => self.frees_in_words(),
            _ => String::new(),
        };
        Asks {
            title: format!("Delete {}?", self.named()),
            text: format!("{what} will be permanently deleted{when}.{branches}{folders}{freed}"),
            button: format!("Delete {}", self.counted()),
        }
    }

    pub fn as_they_were(&self) -> BTreeMap<ThreadId, u64> {
        let picked = self.picked.iter();
        picked.map(|(id, its)| (*id, its.archived_at_ms)).collect()
    }

    fn is_one(&self) -> bool {
        self.picked.len() == 1
    }

    fn named(&self) -> String {
        match self.picked.values().next() {
            Some(its) if self.is_one() => format!("“{}”", its.title),
            _ => self.counted(),
        }
    }

    fn counted(&self) -> String {
        match self.is_one() {
            true => "thread".to_owned(),
            false => count(self.picked.len() as u64, "thread"),
        }
    }

    fn have_branches(&self, index: &Index) -> bool {
        self.any_is_in(index, |project| !project.is_folder)
    }

    fn have_chats(&self) -> bool {
        self.picked.values().any(|its| its.target.is_chat())
    }

    fn have_folders(&self, index: &Index) -> bool {
        self.any_is_in(index, |project| project.is_folder)
    }

    fn any_is_in(&self, index: &Index, is: impl Fn(&Project) -> bool) -> bool {
        let mut picked = self.picked.values();
        picked.any(|its| index.state.project_of(its.target).is_some_and(&is))
    }

    fn frees(&self) -> Option<String> {
        let all: u64 = self.picked.values().filter_map(|its| its.bytes).sum();
        (all >= WORTH_SAYING).then(|| bytes(all))
    }

    fn frees_in_words(&self) -> String {
        let freed = self.frees();
        freed.map_or_else(String::new, |freed| format!(" This frees about {freed}."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{archived::archived, storage_usage::ThreadStorage};
    use meh_proto::{event::Archived, thread::Summary};

    const DAY: u64 = 24 * 60 * 60 * 1000;
    const NOW: u64 = 100 * DAY;

    fn put_away(days: u64) -> impl FnOnce(&mut Summary) {
        move |its| {
            its.archived = Some(Archived::ByHand);
            its.archived_at_ms = Some(NOW - days * DAY);
        }
    }

    fn takes(sizes: &[(ThreadId, u64)]) -> BTreeMap<ThreadId, ThreadStorage> {
        let sizes = sizes.iter().copied();
        sizes
            .map(|(id, mb)| (id, ThreadStorage::by_a_worktree(mb * 1_000_000)))
            .collect()
    }

    fn listed(bench: &Bench, sizes: &[(ThreadId, u64)], its: &Managed) -> Vec<ArchivedThread> {
        archived(&bench.index, &takes(sizes), &its.shows).threads
    }

    fn titles(all: &[ArchivedThread]) -> Vec<&str> {
        all.iter().map(|its| &*its.title).collect()
    }

    #[test]
    fn a_device_lists_whats_put_away_there_by_size_or_age() {
        let mut bench = Bench::new();
        bench.thread("Still open", |_| {});
        let small = bench.thread("Fix a typo", put_away(3));
        bench.thread("Never measured", put_away(9));
        let big = bench.thread("Port the parser", put_away(5));
        let expired = bench.thread("Try pnpm", |its| {
            put_away(40)(its);
            its.expired_at_ms = Some(NOW - 10 * DAY);
        });
        let elsewhere = bench.thread("On another one", put_away(1));
        bench.index.threads.get_mut(&elsewhere).unwrap().worker = DeviceId::made_at(8);

        let sizes = [(small, 2), (big, 700), (expired, 900)];
        let mut its = Managed::on(bench.worker);
        let all = listed(&bench, &sizes, &its);
        assert_eq!(
            titles(&all),
            ["Port the parser", "Fix a typo", "Never measured"]
        );
        assert_eq!(all[0].bytes, Some(700_000_000));
        assert_eq!(
            about(&bench.index, &all[0], NOW),
            "api-server, archived 5 days ago"
        );
        its.shows.first = First::Oldest;
        let all = listed(&bench, &sizes, &its);
        assert_eq!(
            titles(&all),
            ["Never measured", "Port the parser", "Fix a typo"]
        );
        its.shows.words = "typo".into();
        assert_eq!(titles(&listed(&bench, &sizes, &its)), ["Fix a typo"]);
        its.shows.words = "api-server port".into();
        assert_eq!(titles(&listed(&bench, &sizes, &its)), ["Port the parser"]);

        its.shows.words.clear();
        its.turns_to(PutAwayAs::Expired);
        let all = listed(&bench, &sizes, &its);
        assert_eq!(titles(&all), ["Try pnpm"]);
        assert_eq!(all[0].bytes, None, "that was before it expired");
        assert_eq!(
            about(&bench.index, &all[0], NOW),
            "api-server, expired last week"
        );
    }

    #[test]
    fn it_asks_with_what_stays_what_goes_and_how_much_that_frees() {
        let mut bench = Bench::new();
        let one = bench.thread("Fix a typo", put_away(3));
        let two = bench.thread("Port the parser", put_away(5));
        let below = bench.thread("Write the tests", |its| {
            put_away(5)(its);
            its.parent = Some(two);
        });
        let sizes = [(one, 390), (two, 1_100), (below, 100)];
        let mut its = Managed::on(bench.worker);
        let shown = listed(&bench, &sizes, &its);
        let all = &shown;
        let find = |id| all.iter().find(|its| its.thread == id).unwrap();
        assert_eq!(its.says(), None);

        its.picks(find(one));
        let asks = its.asks_to_expire(&bench.index);
        assert_eq!(asks.title, "Expire “Fix a typo”?");
        assert_eq!(
            asks.text,
            "The conversation and branch stay. Everything else is deleted for good, uncommitted changes too. This frees about 390 MB."
        );
        assert_eq!(asks.button, "Expire thread");
        let asks = its.asks_to_delete(&bench.index);
        assert_eq!(asks.title, "Delete “Fix a typo”?");
        assert_eq!(
            asks.text,
            "Its conversation and any uncommitted changes will be permanently deleted. Its branch stays in the repository. This frees about 390 MB."
        );

        its.picks(find(two));
        assert_eq!(its.says().unwrap(), "2 threads, 1.5 GB");
        let asks = its.asks_to_expire(&bench.index);
        assert_eq!(
            (&*asks.title, &*asks.button),
            ("Expire 2 threads?", "Expire 2 threads")
        );
        assert!(
            asks.text
                .starts_with("The conversations and branches stay. ")
        );
        let asks = its.asks_to_delete(&bench.index);
        assert_eq!(
            asks.text,
            "These threads, their subthread and any uncommitted changes will be permanently deleted. Their branches stay in the repository."
        );
        its.picks(find(below));
        let asks = its.asks_to_delete(&bench.index);
        assert!(
            asks.text
                .starts_with("Their conversations and any uncommitted changes"),
            "{asks:?}"
        );
        assert_eq!(its.expires().archived_at_ms[&one], NOW - 3 * DAY);

        let mut after = its.clone();
        let stays = LeftAlone {
            why: [(two, "it was restored".to_owned())].into(),
        };
        after.went(&its.expires().archived_at_ms, &stays);
        let left: Vec<_> = after.picked.into_keys().collect();
        assert_eq!(left, [two], "it's still there to try again");

        let mut now = shown.clone();
        now.retain(|its| its.thread != one);
        let parent = now.iter_mut().find(|its| its.thread == two).unwrap();
        parent.archived_at_ms = NOW;
        its.keeps_only(&now);
        let left: Vec<_> = its.picked.keys().copied().collect();
        assert_eq!(left, [below], "one is gone, and one isn't as it was");

        bench.device_is(|info| info.online = false);
        let asks = its.asks_to_delete(&bench.index);
        assert!(asks.text.contains("permanently deleted, once "), "{asks:?}");
        its.turns_to(PutAwayAs::Expired);
        assert!(!its.has_picked());
    }

    #[test]
    fn deleting_a_sandbox_says_to_push_first() {
        let mut bench = Bench::new();
        let plain = bench.thread("Fix a typo", put_away(3));
        let above = bench.thread("Port the parser", put_away(5));
        let sandboxed = bench.thread("Write the tests", |its| {
            put_away(5)(its);
            (its.parent, its.is_sandboxed) = (Some(above), true);
        });
        let shown = listed(&bench, &[], &Managed::on(bench.worker));
        let asks = |picked: &[ThreadId]| {
            let mut its = Managed::on(bench.worker);
            let picked = shown.iter().filter(|its| picked.contains(&its.thread));
            picked.for_each(|one| its.picks(one));
            its.asks_to_delete(&bench.index).text
        };
        assert_eq!(
            asks(&[sandboxed]),
            "Its conversation and any uncommitted changes will be permanently deleted. First push any commits you want to keep."
        );
        assert_eq!(
            asks(&[above]),
            "This thread, its subthread and any uncommitted changes will be permanently deleted. First push any commits you want to keep."
        );
        assert!(asks(&[plain, sandboxed]).ends_with(PUSH_FIRST));
        assert!(asks(&[plain]).ends_with("Its branch stays in the repository."));
    }

    #[test]
    fn a_chat_and_a_folder_have_no_branch_to_speak_of() {
        let mut bench = Bench::new();
        let chats = bench.chats_in(None);
        let chat = bench.chat(chats, "Plan the trip");
        put_away(3)(&mut bench.index.threads.get_mut(&chat).unwrap().summary);
        let mut its = Managed::on(bench.worker);
        its.picks(&listed(&bench, &[], &its)[0]);
        assert_eq!(
            its.asks_to_expire(&bench.index).text,
            "The conversation stays. Everything else is deleted for good."
        );
        assert_eq!(
            its.asks_to_delete(&bench.index).text,
            "Its conversation and all files will be permanently deleted."
        );
        let state = &mut bench.index.state;
        state.projects.get_mut(&bench.project).unwrap().is_folder = true;
        bench.index.threads.get_mut(&chat).unwrap().target = bench.project.into();
        let mut its = Managed::on(bench.worker);
        its.picks(&listed(&bench, &[], &its)[0]);
        assert_eq!(
            its.asks_to_expire(&bench.index).text,
            "The conversation and project folder stay. Everything else is deleted for good."
        );
        assert_eq!(
            its.asks_to_delete(&bench.index).text,
            "Its conversation will be permanently deleted. Its project folder is kept."
        );
    }
}
