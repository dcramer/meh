use super::*;
use std::{os::unix::fs::PermissionsExt, path::Path};

struct Folder(meh_testing::Folder);

impl Folder {
    fn new() -> Self {
        Self(meh_testing::Folder::new())
    }

    fn says(&self, path: &str, problem: Option<&str>) {
        let problem = problem.map(str::to_owned);
        let answer = Answer {
            shell: "zsh".into(),
            path: path.into(),
            problem,
            is_from_before: false,
        };
        self.runs(&format!(
            "echo '{}'",
            serde_json::to_string(&answer).unwrap()
        ));
    }

    fn runs(&self, script: &str) {
        let text = format!(
            "#!/bin/sh\necho >> '{}/asked'\n{script}\n",
            self.0.display()
        );
        let new = self.0.join("new");
        std::fs::write(&new, text).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(new, self.program()).unwrap();
    }

    fn program(&self) -> PathBuf {
        self.0.join("mehd")
    }

    fn times_asked(&self) -> usize {
        std::fs::read_to_string(self.0.join("asked")).map_or(0, |asked| asked.lines().count())
    }
}

async fn found(path: &SearchPath) -> String {
    path.now().await.unwrap().1
}

fn about(path: &SearchPath) -> Answer {
    path.known.borrow().answer.clone().unwrap()
}

#[tokio::test]
async fn each_start_hears_what_the_shell_says_by_then() {
    let folder = Folder::new();
    folder.says("/one", None);
    let path = SearchPath::new(folder.program());
    assert_eq!(path.latest(), None);
    assert_eq!(found(&path).await, "/one");
    folder.says("/two", None);
    assert_eq!(path.latest().unwrap().1, "/one");
    assert_eq!(found(&path).await, "/two");
}

const SAYS_WHAT_IT_READ_ONCE_IT_MAY: &str = r#"
read -r path < "${0%/*}/startup"
: > "${0%/*}/has-read"
while [ ! -e "${0%/*}/may-say" ]; do sleep 0.01; done
echo "{\"shell\":\"zsh\",\"path\":\"$path\",\"problem\":null}"
"#;

#[tokio::test]
async fn a_start_never_shares_a_question_that_began_before_it() {
    let folder = Folder::new();
    let startup = |path: &str| std::fs::write(folder.0.join("startup"), path).unwrap();
    startup("/one\n");
    folder.runs(SAYS_WHAT_IT_READ_ONCE_IT_MAY);
    let path = SearchPath::new(folder.program());
    let threads = [1, 2, 3, 4].map(ThreadId::made_at);
    let starts = async |thread| path.to_start(thread).await.unwrap().1;
    let first = starts(threads[0]);
    let later = async {
        let has_read = folder.0.join("has-read");
        meh_testing::until(async || has_read.exists(), |has_read| *has_read).await;
        startup("/two\n");
        let may_say = async { std::fs::write(folder.0.join("may-say"), "").unwrap() };
        let [two, three, four] = [threads[1], threads[2], threads[3]].map(starts);
        let (two, three, four, ()) = tokio::join!(biased; two, three, four, may_say);
        (two, three, four)
    };
    let (first, later) = tokio::join!(first, later);
    assert_eq!(first, "/one");
    let two = || "/two".to_owned();
    assert_eq!(later, (two(), two(), two()));
    assert_eq!(folder.times_asked(), 2, "those that wait share the next");
}

#[tokio::test]
async fn one_start_asks_once_and_the_next_hears_what_changed() {
    let folder = Folder::new();
    folder.says("/one", None);
    let path = SearchPath::new(folder.program());
    let (first, second) = (ThreadId::made_at(1), ThreadId::made_at(2));
    let starts = async |thread| path.to_start(thread).await.unwrap().1;
    assert_eq!(starts(first).await, "/one");
    folder.says("/two", None);
    assert_eq!(starts(first).await, "/one");
    assert_eq!(folder.times_asked(), 1);
    assert_eq!(starts(second).await, "/two");

    folder.says("/three", None);
    path.starting.lock().unwrap().remove(&second);
    assert_eq!(starts(second).await, "/three");
    let long_ago = Instant::now().checked_sub(ONE_START);
    path.known.send_modify(|known| known.heard_at = long_ago);
    folder.says("/four", None);
    assert_eq!(starts(first).await, "/four");
    assert_eq!(path.starting.lock().unwrap().len(), 1);
}

#[test]
fn a_slow_answer_is_new_when_it_arrives() {
    let mut known = Known::default();
    assert!(known.is_for_a_start_that_wants(1), "it's on its way");
    known.hear(Answer::default());
    assert!(known.is_for_a_start_that_wants(1));
    known.heard_at = Instant::now().checked_sub(ONE_START);
    assert!(!known.is_for_a_start_that_wants(1));
}

#[tokio::test]
async fn a_shell_that_fails_leaves_what_it_said_before_and_then_holds_nobody_up() {
    let folder = Folder::new();
    folder.says("/given", Some("zsh is slow"));
    let path = SearchPath::new(folder.program());
    assert_eq!(found(&path).await, "/given");
    assert!(!about(&path).is_from_before);
    folder.says("/good", None);
    assert_eq!(found(&path).await, "/good");
    assert_eq!(about(&path).problem, None);
    for _ in 0..2 {
        folder.says("/given", Some("zsh is slow"));
        assert_eq!(found(&path).await, "/good");
        let answer = about(&path);
        assert_eq!(answer.problem.as_deref(), Some("zsh is slow"));
        assert!(answer.is_from_before);
    }
    let program = folder.program();
    folder.runs(&format!(
        "while [ -e '{}' ]; do sleep 0.05; done",
        program.display()
    ));
    assert_eq!(found(&path).await, "/good");
    let answer = about(&path);
    assert_eq!(answer.problem.as_deref(), Some("zsh is slow"), "it waited");
}

#[tokio::test]
async fn without_an_answer_its_mehds_own() {
    let path = SearchPath::new(Path::new("/opt/gone/mehd").to_owned());
    assert_eq!(found(&path).await, std::env::var("PATH").unwrap());
    let problem = about(&path).problem.unwrap();
    assert!(problem.contains("couldn't ask your shell"), "{problem}");
}

#[test]
fn a_program_is_the_first_one_that_can_run() {
    let folder = Folder::new();
    let put = |place: &str, mode| {
        let place = folder.0.join(place);
        std::fs::create_dir_all(&place).unwrap();
        let program = place.join("git");
        std::fs::write(&program, "").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(mode)).unwrap();
        (place.display().to_string(), program)
    };
    let (cant_run, _) = put("cant-run", 0o644);
    let (first, program) = put("first", 0o755);
    let (second, _) = put("second", 0o755);
    std::fs::create_dir_all(folder.0.join("is-a-folder/git")).unwrap();
    let is_a_folder = folder.0.join("is-a-folder").display().to_string();
    let path = ["", "bin", "/none", &cant_run, &is_a_folder, &first, &second].join(":");
    assert_eq!(found_in(&path, "git"), Some(program));
    assert_eq!(found_in(&path, "hg"), None);
    assert_eq!(found_in("", "git"), None);
}
