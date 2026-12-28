use super::*;
use std::os::unix::fs::PermissionsExt as _;

struct Home {
    folder: meh_testing::TestDir,
}

impl Home {
    fn new() -> Self {
        let folder = meh_testing::TestDir::new();
        Self { folder }
    }

    fn config(&self, text: &str) -> CredentialHelper {
        self.folder.write("gitconfig", text);
        CredentialHelper::with_config(&self.folder.join("gitconfig"), Duration::from_secs(10))
    }

    fn program(&self, name: &str, script: &str) {
        self.folder.write(name, format!("#!/bin/sh\n{script}\n"));
        let can_run = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.folder.join(name), can_run).unwrap();
    }

    fn asked(&self) -> usize {
        let asked = std::fs::read_to_string(self.folder.join("asked"));
        asked.map_or(0, |asked| asked.lines().count())
    }

    fn counting(&self, script: &str) -> String {
        let asked = self.folder.join("asked");
        format!(
            "[credential]\nhelper = \"!f() {{ echo $1 >> {}; {script}; }}; f\"\n",
            asked.display()
        )
    }
}

fn url() -> Url {
    "https://code.example/acme/tools.git".parse().unwrap()
}

const GIVES: &str = "echo username=dana && echo password=its-secret";

#[tokio::test]
async fn it_takes_what_a_helper_gives_and_never_tells_it_to_store_or_erase() {
    let home = Home::new();
    let helper = home.config(&home.counting(GIVES));
    let given = helper.credential(&url(), false).await;
    assert!(given == Some(Credential::new("dana", "its-secret")));
    let asked = std::fs::read_to_string(home.folder.join("asked")).unwrap();
    assert_eq!(asked, "get\n");
}

#[tokio::test]
async fn one_that_gives_nothing_rests_until_somebody_asks() {
    let home = Home::new();
    let helper = home.config(&home.counting("exit 1"));
    for (retries_now, asked) in [(false, 1), (false, 1), (true, 2)] {
        assert!(helper.credential(&url(), retries_now).await.is_none());
        assert_eq!(home.asked(), asked);
    }
    let another = "https://code.example/acme/another.git".parse().unwrap();
    assert!(helper.credential(&another, false).await.is_none());
    assert_eq!(home.asked(), 3, "it may know another repository");
}

#[tokio::test]
async fn one_that_hangs_is_stopped() {
    let home = Home::new();
    let helper = CredentialHelper {
        limit: Duration::from_millis(50),
        ..home.config(&home.counting("sleep 600 & sleep 600"))
    };
    assert!(helper.credential(&url(), false).await.is_none());
    assert!(helper.rests("https://code.example", &url()));
}

#[tokio::test]
async fn git_asks_nobody_when_no_helper_answers() {
    let home = Home::new();
    let asks = format!(
        "echo asked >> {}; echo x",
        home.folder.join("asked").display()
    );
    home.program("askpass", &asks);
    let askpass = home.folder.join("askpass");
    let helper = home.config(&format!("[core]\naskPass = {}\n", askpass.display()));
    assert!(helper.credential(&url(), false).await.is_none());
    assert_eq!(home.asked(), 0);
}

#[tokio::test]
async fn a_helper_is_found_on_the_persons_path_and_not_on_a_services() {
    let home = Home::new();
    home.program("only-for-people", GIVES);
    let config = "[credential]\nhelper = !only-for-people\n";
    let bare = "/usr/bin:/bin";
    let theirs = format!("{}:{bare}", home.folder.join("").display());
    for (path, is_found) in [(bare.to_owned(), false), (theirs, true)] {
        let with_path = CredentialHelper::new(move || {
            let path = ("PATH".to_owned(), path.clone());
            Box::pin(async { Some(path) })
        });
        let helper = CredentialHelper {
            search_path: with_path.search_path,
            ..home.config(config)
        };
        assert_eq!(helper.credential(&url(), false).await.is_some(), is_found);
    }
}

#[tokio::test]
async fn each_source_is_tried_in_order_and_the_one_that_worked_first_next_time() {
    use CredentialSource::{Anonymous, CredentialHelper, SignIn};
    let tries = async |allowed: &[_], remembered, works, denied: fn() -> Denied<&'static str>| {
        let mut tried = vec![];
        let found = first_with_access(allowed, remembered, |source| {
            tried.push(source);
            std::future::ready(if source == works {
                Ok(())
            } else {
                Err(denied())
            })
        });
        let found = found.await.map(|(source, ())| source);
        (found, tried)
    };
    let all = CredentialSource::ALL;
    let no_access = || Denied::NoAccess;
    assert_eq!(
        tries(all, None, SignIn, no_access).await,
        (Ok(SignIn), all.to_vec())
    );
    assert_eq!(
        tries(all, Some(SignIn), SignIn, no_access).await,
        (Ok(SignIn), vec![SignIn])
    );
    assert_eq!(
        tries(all, Some(SignIn), CredentialHelper, no_access).await,
        (
            Ok(CredentialHelper),
            vec![SignIn, Anonymous, CredentialHelper]
        )
    );
    assert_eq!(
        tries(&[Anonymous], Some(SignIn), SignIn, no_access).await,
        (Err(Denied::NoAccess), vec![Anonymous])
    );
    assert_eq!(
        tries(all, None, SignIn, || Denied::Failed("down")).await,
        (Err(Denied::Failed("down")), vec![Anonymous])
    );
    assert_eq!(
        tries(all, None, SignIn, || Denied::Throttled("slow")).await,
        (Ok(SignIn), all.to_vec())
    );
    let slow = || Denied::Throttled("slow");
    assert_eq!(
        tries(all, Some(Anonymous), SignIn, slow).await,
        (Err(slow()), vec![Anonymous]),
        "what's read differently once isn't remembered"
    );
}
