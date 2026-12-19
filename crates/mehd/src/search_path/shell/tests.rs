use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

const GIVEN: &str = "/usr/bin:/bin";
const SAYS_ITS_PATH: &str = "#!/bin/sh\nprintf '%s[%s]%s\\n' \"$2\" \"$PATH\" \"$2\"\n";

struct Person(PathBuf);

impl Person {
    fn new() -> Self {
        let name = format!("meh shell-{:x}", rand::random::<u64>());
        let person = Self(std::env::temp_dir().join(name));
        person.writes("me hd", SAYS_ITS_PATH);
        person
    }

    fn writes(&self, file: &str, text: &str) -> &Self {
        let file = self.0.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        self
    }

    fn has(&self, file: &str) -> Option<String> {
        fs::read_to_string(self.0.join(file)).ok()
    }

    fn asks_for(&self, took: impl Fn() -> Duration + 'static, shell: &Path) -> Answer {
        let home = ("HOME".into(), self.0.clone().into());
        let question = Question {
            shell: shell.to_owned(),
            program: self.0.join("me hd"),
            folder: self.0.clone(),
            environment: vec![home, ("SECRET".into(), "given".into())],
            given: Given::all_stays(GIVEN.to_owned()),
            took: Box::new(took),
            limit: LIMIT,
        };
        let (answer, left) = question.ask();
        left.into_iter().for_each(Left::stop);
        answer
    }

    fn asks(&self, shell: &Path) -> Answer {
        self.asks_for(|| Duration::ZERO, shell)
    }

    fn finds(&self, shell: &Path) -> Vec<String> {
        let answer = self.asks(shell);
        assert_eq!(answer.problem, None);
        answer.path.split(':').map(str::to_owned).collect()
    }
}

impl Drop for Person {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn installed(shell: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut all = std::env::split_paths(&path).map(|folder| folder.join(shell));
    all.find(|path| path.is_file())
}

fn each_installed() -> impl Iterator<Item = (PathBuf, &'static str)> {
    let files = [("zsh", ".zshrc"), ("bash", ".bashrc")];
    let all = files.map(|(shell, file)| Some((installed(shell)?, file)));
    all.into_iter().flatten()
}

#[test]
fn every_startup_file_of_a_new_terminal_counts() {
    let person = Person::new();
    for file in [
        ".zshenv",
        ".zprofile",
        ".zshrc",
        ".zlogin",
        ".bash_profile",
        ".bashrc",
        ".profile",
    ] {
        person.writes(file, &format!("export PATH=/from{file}:$PATH\n"));
    }
    let fish = "set -gx PATH /from.fish $PATH\n";
    person.writes(".config/fish/config.fish", fish);
    person.writes(".tcshrc", "setenv PATH /from.tcshrc:$PATH\n");
    person.writes(".login", "setenv PATH /from.login:$PATH\n");
    let nu = "$env.PATH = ($env.PATH | prepend \"/from.nu\")\n";
    person.writes(".config/nushell/config.nu", nu);
    for (shell, wanted) in [
        (
            "zsh",
            &[
                "/from.zlogin",
                "/from.zshrc",
                "/from.zprofile",
                "/from.zshenv",
            ][..],
        ),
        ("bash", &["/from.bashrc", "/from.bash_profile"]),
        ("dash", &["/from.profile"]),
        ("fish", &["/from.fish"]),
        ("tcsh", &["/from.login", "/from.tcshrc"]),
        ("nu", &["/from.nu"]),
    ] {
        let Some(program) = installed(shell) else {
            continue;
        };
        let found = person.finds(&program);
        let from_files = found.iter().filter(|folder| folder.starts_with("/from."));
        assert!(from_files.eq(wanted), "{shell}: {found:?}");
        assert_eq!(found[0], wanted[0], "{shell}");
        assert!(found.iter().any(|folder| folder == "/usr/bin"), "{shell}");
    }
}

#[test]
fn a_profile_that_sets_path_anew_keeps_what_a_container_set() {
    let person = Person::new();
    person.writes(".bash_profile", "export PATH=/usr/bin:/only\n");
    let found = person.finds(&installed("bash").unwrap());
    assert_eq!(found, ["/usr/bin", "/only", "/bin"]);
}

#[test]
fn what_only_an_interactive_login_reads_counts() {
    let person = Person::new();
    let guarded = "[[ $- == *i* ]] || return\nexport PATH=/guarded:$PATH\n";
    person.writes(".bash_profile", guarded);
    assert_eq!(person.finds(&installed("bash").unwrap())[0], "/guarded");
}

#[test]
fn only_path_comes_out_of_a_noisy_startup_file() {
    let noise = "export TOKEN=hush PATH=/new:$PATH\nset -x\nenv\necho '[]' \"$PATH\"\n\
                 head -c 3000000 /dev/zero\necho hush >&2\n";
    for (shell, file) in each_installed() {
        let person = Person::new();
        let answer = person.writes(file, noise).asks(&shell);
        assert_eq!(answer.problem, None, "{file}");
        assert!(answer.path.starts_with("/new:"), "{}", answer.path);
        let said = serde_json::to_string(&answer).unwrap();
        assert!(!said.contains("hush"), "{said}");
    }
}

#[test]
fn a_question_in_a_startup_file_gets_no_answer_and_stops_nothing() {
    let asks = "read answer\necho \"${answer:-nothing}\" > ~/heard\nexport PATH=/new:$PATH\n\
                (: < /dev/tty) 2> /dev/null && echo yes > ~/terminal\n";
    for (shell, file) in each_installed() {
        let person = Person::new();
        assert_eq!(person.writes(file, asks).finds(&shell)[0], "/new");
        assert_eq!(person.has("heard").as_deref(), Some("nothing\n"));
    }
}

#[test]
fn a_slow_startup_file_is_waited_for() {
    for (shell, file) in each_installed() {
        let person = Person::new();
        person.writes(file, "sleep 1\nexport PATH=/new:$PATH\n");
        assert_eq!(person.finds(&shell)[0], "/new");
    }
}

fn runs(pid: &str) -> bool {
    let mut kill = Command::new("kill");
    let asked = kill.args(["-0", pid.trim()]).stderr(Stdio::null()).status();
    asked.unwrap().success()
}

#[test]
fn a_startup_file_that_never_ends_is_stopped_with_all_it_started() {
    for (shell, file) in each_installed() {
        let person = Person::new();
        let hangs = "sleep 600 &\necho $! > ~/left\nsleep 600\nexport PATH=/new:$PATH\n";
        let left = person.0.join("left");
        let has_left_it = move || fs::read_to_string(&left).is_ok_and(|pid| pid.ends_with('\n'));
        let took = move || match has_left_it() {
            true => LIMIT,
            false => Duration::ZERO,
        };
        let answer = person.writes(file, hangs).asks_for(took, &shell);
        let name = &answer.shell;
        let problem = format!("{name} didn't start within 10 s. Agents may miss programs");
        assert_eq!(answer.problem.as_deref(), Some(&*problem));
        assert_eq!(answer.path, GIVEN);
        assert!(!runs(&person.has("left").unwrap()), "{file}");
    }
}

#[test]
fn what_a_startup_file_leaves_running_neither_delays_the_answer_nor_stays() {
    for (shell, file) in each_installed() {
        let person = Person::new();
        let agent = "sleep 600 &\necho $! > ~/left\nexport PATH=/new:$PATH\n";
        assert_eq!(person.writes(file, agent).finds(&shell)[0], "/new");
        assert!(!runs(&person.has("left").unwrap()), "{file}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn what_left_its_group_is_stopped_too() {
    let Some(setsid) = installed("setsid") else {
        return;
    };
    let person = Person::new();
    let setsid = setsid.display();
    let line = format!("{setsid} -f sh -c 'echo $$ > ~/left; exec sleep 600'\nsleep 1\n");
    person.writes(".bashrc", &line);
    person.finds(&installed("bash").unwrap());
    assert!(!runs(&person.has("left").unwrap()));
}

#[test]
fn a_startup_file_that_becomes_another_program_is_a_problem_unless_it_knows_better() {
    for (shell, file) in each_installed() {
        let person = Person::new();
        let answer = person.writes(file, "exec true\n").asks(&shell);
        let problem = answer.problem.unwrap();
        assert!(
            problem.contains("ended before it said its PATH"),
            "{problem}"
        );
        let knows = format!("[ -n \"${ASKING}\" ] || exec true\nexport PATH=/new:$PATH\n");
        assert_eq!(person.writes(file, &knows).finds(&shell)[0], "/new");
    }
}

#[test]
fn a_user_without_a_shell_gets_what_mehd_has() {
    let person = Person::new();
    let answer = person.asks(Path::new("/usr/sbin/nologin"));
    assert_eq!((answer.path.as_str(), answer.problem), (GIVEN, None));
    let answer = person.asks(Path::new("/opt/gone/zsh"));
    let problem = "zsh couldn't start. Agents may miss programs";
    assert_eq!(answer.problem.as_deref(), Some(problem));
    assert_eq!(answer.path, GIVEN);
}

fn find(mut output: impl Read, word: &str) -> Option<String> {
    let mut ear = Ear::for_a_path_beside(word);
    loop {
        match ear.hear(&mut output) {
            Heard::Noise => {}
            Heard::Path(path) => return Some(path),
            Heard::Enough => return None,
        }
    }
}

#[test]
fn an_answer_is_found_however_it_arrives() {
    struct Bytes<'a>(&'a [u8], usize);
    impl Read for Bytes<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let read = self.0.len().min(self.1);
            buffer[..read].copy_from_slice(&self.0[..read]);
            self.0 = &self.0[read..];
            Ok(read)
        }
    }
    let said = b"mehd path abc\nabc\n[abab[/a:/b]abc\nbye";
    for at_once in 1..said.len() {
        assert_eq!(find(Bytes(said, at_once), "abc"), None);
    }
    let said = b"mehd path abc\nabc\n[ababc[/a:/b]abc\nbye";
    for at_once in 1..said.len() {
        let found = find(Bytes(said, at_once), "abc");
        assert_eq!(found.as_deref(), Some("/a:/b"));
    }
    let endless = [b"abc[".to_vec(), vec![b'x'; LONGEST * 2]].concat();
    assert_eq!(find(&*endless, "abc"), None);
}
