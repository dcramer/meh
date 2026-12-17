use crate::words;
use meh_link::api::{Index, UnsavedFolder, family};
use meh_proto::id::ThreadId;

#[derive(Debug, PartialEq)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub button: &'static str,
}

pub fn kept(index: &Index, thread: ThreadId) -> Vec<UnsavedFolder> {
    if index
        .workers
        .values()
        .all(|worker| worker.unsaved.is_empty())
    {
        return vec![];
    }
    let threads: Vec<_> = [thread]
        .into_iter()
        .chain(family(&index.threads, thread))
        .filter(|id| crate::sidebar::is_archived(index, *id))
        .collect();
    let kept = index.workers.values().flat_map(|worker| &worker.unsaved);
    kept.filter(|it| threads.contains(&it.thread))
        .cloned()
        .collect()
}

pub fn why_kept(kept: &[UnsavedFolder]) -> Option<String> {
    let unpushed: u64 = kept.iter().map(|it| u64::from(it.unpushed)).sum();
    if kept.iter().any(|it| it.uncommitted) {
        return Some("Uncommitted changes".to_owned());
    }
    (unpushed > 0).then(|| format!("{} not pushed", words::count(unpushed, "commit")))
}

pub fn ask_about(index: &Index, unsaved: &[UnsavedFolder]) -> Option<Question> {
    let (title, button) = match unsaved {
        [] => return None,
        [one] => {
            let listed = index.threads.get(&one.thread)?;
            let title = format!("Delete the folder of “{}”?", listed.summary.title);
            (title, "Delete folder")
        }
        several => {
            let folders = words::count(several.len() as u64, "folder");
            (format!("Delete {folders}?"), "Delete folders")
        }
    };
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
    Some(Question {
        title,
        text: text.join(" "),
        button,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;

    #[test]
    fn an_archived_thread_says_why_its_folder_or_a_subthreads_is_still_there() {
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
        let worker = bench.index.workers.get_mut(&bench.worker).unwrap();
        worker.unsaved = vec![folder(open, true, 0), folder(child, false, 2)];
        let why = |bench: &Bench, thread| why_kept(&kept(&bench.index, thread));
        assert_eq!(why(&bench, top).unwrap(), "2 commits not pushed");
        assert_eq!(why(&bench, open), None, "it isn't archived");
        let worker = bench.index.workers.get_mut(&bench.worker).unwrap();
        worker.unsaved.push(folder(top, true, 1));
        assert_eq!(why(&bench, top).unwrap(), "Uncommitted changes");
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
        assert_eq!(changes.title, "Delete the folder of “Fix the race”?");
        assert_eq!(changes.text, "Changes that aren't committed would be lost.");
        assert_eq!(changes.button, "Delete folder");

        let commit = ask(&[folder(race, false, 1)]).unwrap();
        assert_eq!(
            commit.text,
            "1 commit isn't pushed. It stays on its branch."
        );

        let both = ask(&[folder(race, true, 1), folder(tests, false, 2)]).unwrap();
        assert_eq!(both.title, "Delete 2 folders?");
        assert_eq!(
            both.text,
            "Changes that aren't committed would be lost. \
             3 commits aren't pushed. They stay on their branch."
        );
    }
}
