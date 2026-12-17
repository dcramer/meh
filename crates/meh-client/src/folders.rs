use crate::words;
use meh_link::api::{Index, UnsavedFolder};

#[derive(Debug, PartialEq)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub button: &'static str,
}

pub fn ask_about(index: &Index, unsaved: &[UnsavedFolder]) -> Option<Question> {
    let (title, button) = match unsaved {
        [] => return None,
        [one] => {
            let listed = index.threads.get(&one.thread)?;
            let title = format!("Delete the folder of “{}” too?", listed.summary.title);
            (title, "Delete folder")
        }
        several => {
            let folders = words::count(several.len() as u64, "folder");
            (format!("Delete {folders} too?"), "Delete folders")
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
        assert_eq!(changes.title, "Delete the folder of “Fix the race” too?");
        assert_eq!(changes.text, "Changes that aren't committed would be lost.");
        assert_eq!(changes.button, "Delete folder");

        let commit = ask(&[folder(race, false, 1)]).unwrap();
        assert_eq!(
            commit.text,
            "1 commit isn't pushed. It stays on its branch."
        );

        let both = ask(&[folder(race, true, 1), folder(tests, false, 2)]).unwrap();
        assert_eq!(both.title, "Delete 2 folders too?");
        assert_eq!(
            both.text,
            "Changes that aren't committed would be lost. \
             3 commits aren't pushed. They stay on their branch."
        );
    }
}
