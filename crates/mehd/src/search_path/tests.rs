use super::*;
use std::{os::unix::fs::PermissionsExt, path::Path, time::Instant};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let name = format!("meh-path-{:x}", rand::random::<u64>());
        let folder = Self(std::env::temp_dir().join(name));
        std::fs::create_dir_all(&folder.0).unwrap();
        folder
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

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

#[tokio::test]
async fn many_starts_at_once_ask_once() {
    let folder = Folder::new();
    folder.runs("sleep 0.5; echo '{\"shell\":\"zsh\",\"path\":\"/one\",\"problem\":null}'");
    let path = SearchPath::new(folder.program());
    let (one, two, three) = tokio::join!(found(&path), found(&path), found(&path));
    assert_eq!([one, two, three], ["/one"; 3]);
    assert_eq!(folder.times_asked(), 1);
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
    folder.runs("sleep 5");
    let started = Instant::now();
    assert_eq!(found(&path).await, "/good");
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn without_an_answer_its_mehds_own() {
    let path = SearchPath::new(Path::new("/opt/gone/mehd").to_owned());
    assert_eq!(found(&path).await, std::env::var("PATH").unwrap());
    let problem = about(&path).problem.unwrap();
    assert!(problem.contains("couldn't ask your shell"), "{problem}");
}
