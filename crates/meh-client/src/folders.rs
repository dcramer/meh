use crate::{
    sidebar::{archiving_stops, is_archived},
    words,
};
use meh_link::api::{Index, UnsavedFolder, family};
use meh_proto::id::ThreadId;

#[derive(Debug, PartialEq)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub button: &'static str,
}

#[derive(Debug, PartialEq)]
pub struct BeforeArchiving {
    pub title: String,
    pub text: String,
    pub button: &'static str,
    pub folders: Option<FoldersToo>,
}

#[derive(Debug, PartialEq)]
pub struct FoldersToo {
    pub label: String,
    pub text: String,
    pub starts_ticked: bool,
}

#[derive(Debug, PartialEq)]
pub struct Checking {
    pub text: String,
    pub button: &'static str,
}

fn is_chat(index: &Index, thread: ThreadId) -> bool {
    let listed = index.threads.get(&thread);
    listed.is_some_and(|listed| index.state.is_for_chats(listed.project))
}

fn are_chats(index: &Index, unsaved: &[UnsavedFolder]) -> bool {
    unsaved.iter().any(|it| is_chat(index, it.thread))
}

pub fn while_checking(index: &Index, thread: ThreadId) -> Checking {
    let worker_of = |id| index.threads.get(&id).map(|listed| listed.worker);
    let below = family(&index.threads, thread).into_iter();
    let below = below.filter(|id| worker_of(*id) == worker_of(thread) && !is_archived(index, *id));
    let (what, button) = match below.count() as u64 + 1 {
        1 if is_chat(index, thread) => ("its files".to_owned(), "Archive and keep them"),
        1 => ("its worktree".to_owned(), "Archive and keep it"),
        several => (words::count(several, "worktree"), "Archive and keep them"),
    };
    Checking {
        text: format!("Checking {what} for unsaved work"),
        button,
    }
}

pub fn before_archiving(
    index: &Index,
    thread: ThreadId,
    unsaved: &[UnsavedFolder],
) -> Option<BeforeArchiving> {
    let stops = archiving_stops(index, thread);
    let label = match unsaved {
        [] => None,
        _ if is_chat(index, thread) => Some("Delete its files too".to_owned()),
        [one] if one.thread == thread => Some("Delete its worktree too".to_owned()),
        [_] => Some("Delete its subthread's worktree too".to_owned()),
        several => {
            let worktrees = words::count(several.len() as u64, "worktree");
            Some(format!("Delete {worktrees} too"))
        }
    };
    if stops.is_none() && label.is_none() {
        return None;
    }
    let listed = index.threads.get(&thread)?;
    Some(BeforeArchiving {
        title: format!("Archive “{}”?", listed.summary.title),
        button: if stops.is_some() {
            "Stop and archive"
        } else {
            "Archive"
        },
        text: stops.unwrap_or_default(),
        folders: label.map(|label| FoldersToo {
            label,
            text: match is_chat(index, thread) {
                true => how_long_kept(index.state.advanced.archived_days),
                false => what_goes(unsaved),
            },
            starts_ticked: !is_chat(index, thread),
        }),
    })
}

fn how_long_kept(days: Option<u32>) -> String {
    match days {
        Some(days) => {
            let days = words::count(u64::from(days), "day");
            format!("Otherwise they're kept for {days}.")
        }
        None => "Otherwise they're kept.".to_owned(),
    }
}

pub fn kept(index: &Index, thread: ThreadId) -> Vec<UnsavedFolder> {
    let threads = [thread].into_iter();
    let threads = threads.chain(family(&index.threads, thread));
    let archived = threads.filter(|id| is_archived(index, *id));
    let kept = archived.filter_map(|id| index.threads.get(&id)?.there.unsaved.clone());
    kept.collect()
}

pub fn ask_about(index: &Index, unsaved: &[UnsavedFolder]) -> Option<Question> {
    if are_chats(index, unsaved) {
        let title = match unsaved {
            [one] => &*index.threads.get(&one.thread)?.summary.title,
            _ => "",
        };
        return Some(Question {
            title: match title {
                "" => "Delete the files of these chats?".to_owned(),
                title => format!("Delete the files of “{title}”?"),
            },
            text: "They would be lost.".to_owned(),
            button: "Delete files",
        });
    }
    let (title, button) = match unsaved {
        [] => return None,
        [one] => {
            let listed = index.threads.get(&one.thread)?;
            let title = format!("Delete the worktree of “{}”?", listed.summary.title);
            (title, "Delete worktree")
        }
        several => {
            let worktrees = words::count(several.len() as u64, "worktree");
            (format!("Delete {worktrees}?"), "Delete worktrees")
        }
    };
    Some(Question {
        title,
        text: what_goes(unsaved),
        button,
    })
}

fn what_goes(unsaved: &[UnsavedFolder]) -> String {
    let uncommitted = unsaved.iter().any(|it| it.uncommitted);
    let lost = uncommitted.then(|| "Changes that aren't committed would be lost.".to_owned());
    let unpushed = match unsaved.iter().map(|it| u64::from(it.unpushed)).sum() {
        0 => None,
        1 => Some("1 commit isn't pushed. It stays on its branch.".to_owned()),
        n => Some(format!(
            "{n} commits aren't pushed. They stay on their branch."
        )),
    };
    let text: Vec<_> = lost.into_iter().chain(unpushed).collect();
    text.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_testing::Pretend as _;

    #[test]
    fn an_archived_thread_has_the_folders_kept_for_it_and_its_subthreads() {
        let mut bench = Bench::new();
        let archived = |s: &mut meh_proto::thread::Summary| {
            s.archived = Some(meh_proto::event::Archived::Merged);
        };
        let top = bench.thread("Top", archived);
        let child = bench.thread("Child", |s| (s.parent, _) = (Some(top), archived(s)));
        let open = bench.thread("Open", |_| {});
        let folder = |thread, uncommitted, unpushed| UnsavedFolder {
            thread,
            uncommitted,
            unpushed,
        };
        for its in [folder(open, true, 0), folder(child, false, 2)] {
            let listed = bench.index.threads.get_mut(&its.thread).unwrap();
            listed.there.unsaved = Some(its);
        }
        assert_eq!(kept(&bench.index, top), [folder(child, false, 2)]);
        assert_eq!(kept(&bench.index, open), [], "it isn't archived");
    }

    #[test]
    fn a_chat_has_files_and_not_a_worktree() {
        let mut bench = Bench::new();
        let chats = bench.chats_in(None);
        let chat = bench.chat(chats, "Compare phones");
        let files = [UnsavedFolder {
            thread: chat,
            uncommitted: true,
            unpushed: 0,
        }];
        assert_eq!(before_archiving(&bench.index, chat, &[]), None);
        let asks = before_archiving(&bench.index, chat, &files).unwrap();
        let folders = asks.folders.unwrap();
        assert_eq!(folders.label, "Delete its files too");
        assert_eq!(folders.text, "Otherwise they're kept for 30 days.");
        assert!(!folders.starts_ticked);
        let asks = ask_about(&bench.index, &files).unwrap();
        assert_eq!(asks.title, "Delete the files of “Compare phones”?");
        assert_eq!(
            (&*asks.text, asks.button),
            ("They would be lost.", "Delete files")
        );
    }

    #[test]
    fn it_says_what_its_checking_and_counts_only_whats_looked_at() {
        let mut bench = Bench::new();
        let race = bench.thread("Fix the race", |_| {});
        let says = |bench: &Bench, thread| {
            let Checking { text, button } = while_checking(&bench.index, thread);
            (text, button)
        };
        let one = "Checking its worktree for unsaved work".to_owned();
        assert_eq!(says(&bench, race), (one.clone(), "Archive and keep it"));
        bench.thread("Done", |s| {
            s.parent = Some(race);
            s.archived = Some(meh_proto::event::Archived::Merged);
        });
        assert_eq!(says(&bench, race).0, one, "that one was looked at before");
        bench.thread("Write tests", |s| s.parent = Some(race));
        let two = "Checking 2 worktrees for unsaved work".to_owned();
        assert_eq!(says(&bench, race), (two, "Archive and keep them"));

        let chats = bench.chats_in(None);
        let chat = bench.chat(chats, "Compare phones");
        let files = "Checking its files for unsaved work".to_owned();
        assert_eq!(says(&bench, chat), (files, "Archive and keep them"));
    }

    #[test]
    fn everything_archiving_needs_to_ask_is_asked_at_once() {
        let mut bench = Bench::new();
        let race = bench.thread("Fix the race", |_| {});
        let tests = bench.thread("Write tests", |s| s.parent = Some(race));
        let folder = |thread, uncommitted, unpushed| UnsavedFolder {
            thread,
            uncommitted,
            unpushed,
        };
        let (changes, commit) = (folder(race, true, 0), folder(tests, false, 1));
        let ask = |bench: &Bench, unsaved: &[UnsavedFolder]| {
            before_archiving(&bench.index, race, unsaved)
        };
        assert_eq!(ask(&bench, &[]), None, "nothing stops and nothing is lost");

        let asks = ask(&bench, std::slice::from_ref(&changes)).unwrap();
        assert_eq!(asks.title, "Archive “Fix the race”?");
        assert_eq!((asks.text.as_str(), asks.button), ("", "Archive"));
        let folders = asks.folders.unwrap();
        assert_eq!(folders.label, "Delete its worktree too");
        assert_eq!(folders.text, "Changes that aren't committed would be lost.");
        assert!(folders.starts_ticked);
        let asks = ask(&bench, std::slice::from_ref(&commit)).unwrap();
        let label = asks.folders.unwrap().label;
        assert_eq!(label, "Delete its subthread's worktree too");

        bench
            .index
            .threads
            .get_mut(&race)
            .unwrap()
            .changes(|s| s.pretend("running", true));
        let asks = ask(&bench, &[]).unwrap();
        assert_eq!(asks.button, "Stop and archive");
        assert_eq!(asks.folders, None);
        let asks = ask(&bench, &[changes, commit]).unwrap();
        assert_eq!(asks.text, "It's running.");
        assert_eq!(asks.button, "Stop and archive");
        assert_eq!(
            asks.folders.unwrap(),
            FoldersToo {
                label: "Delete 2 worktrees too".into(),
                text: "Changes that aren't committed would be lost. \
                       1 commit isn't pushed. It stays on its branch."
                    .into(),
                starts_ticked: true,
            }
        );
    }

    #[test]
    fn it_says_what_would_be_lost_and_what_stays() {
        let mut bench = Bench::new();
        let (race, tests) = (
            bench.thread("Fix the race", |_| {}),
            bench.thread("Write tests", |_| {}),
        );
        let folder = |thread, uncommitted, unpushed| UnsavedFolder {
            thread,
            uncommitted,
            unpushed,
        };
        let ask = |unsaved: &[UnsavedFolder]| ask_about(&bench.index, unsaved);
        assert_eq!(ask(&[]), None);

        let changes = ask(&[folder(race, true, 0)]).unwrap();
        assert_eq!(changes.title, "Delete the worktree of “Fix the race”?");
        assert_eq!(changes.text, "Changes that aren't committed would be lost.");
        assert_eq!(changes.button, "Delete worktree");

        let commit = ask(&[folder(race, false, 1)]).unwrap();
        assert_eq!(
            commit.text,
            "1 commit isn't pushed. It stays on its branch."
        );

        let both = ask(&[folder(race, true, 1), folder(tests, false, 2)]).unwrap();
        assert_eq!(both.title, "Delete 2 worktrees?");
        assert_eq!(
            both.text,
            "Changes that aren't committed would be lost. \
             3 commits aren't pushed. They stay on their branch."
        );
    }
}
