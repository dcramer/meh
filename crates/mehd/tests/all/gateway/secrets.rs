use super::{
    load::{comes_back, leaves},
    *,
};
use meh_link::api::{files::GetFile, members::GetLog, notifications::Happened};
use meh_proto::id::SecretRequestId;
use std::{fs, path::Path};

const VALUE: &str = "sk_test_gateway_7be20";

fn holds(folder: &Path, value: &str) -> Vec<PathBuf> {
    let mut found = vec![];
    for one in fs::read_dir(folder).unwrap() {
        let path = one.unwrap().path();
        if path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            found.extend(holds(&path, value));
            continue;
        }
        let bytes = fs::read(&path).unwrap_or_default();
        let mut parts = bytes.windows(value.len());
        if parts.any(|part| part == value.as_bytes()) {
            found.push(path);
        }
    }
    found
}

impl Remote {
    async fn needs_a_key(&self, thread: ThreadId) -> SecretRequestId {
        let (name, why) = ("STRIPE_KEY".to_owned(), "To try a payment.".to_owned());
        let worker = self.local_device.worker();
        worker
            .ask_secret(thread, name, why, 60, None)
            .await
            .unwrap();
        let asks = async || {
            let index = self.net.gateway.index();
            index.threads[&thread].summary.secret.clone()
        };
        let asks = meh_testing::until(asks, Option::is_some).await;
        asks.unwrap().id
    }

    async fn gives(
        &self,
        thread: ThreadId,
        request: SecretRequestId,
        value: Option<&str>,
    ) -> Result<(), ClientError> {
        let value = value.map(|value| Hidden(value.to_owned()));
        let asked = GiveSecret {
            thread,
            request,
            value,
        };
        self.app.ask(asked).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_goes_straight_to_the_device_and_waits_for_none_thats_off() {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("one").await;
    let request = remote.needs_a_key(thread).await;
    let notification = async || {
        let unread = remote.net.gateway.index().notifications.unread;
        unread.get(&thread).map(|its| its.what.clone())
    };
    let needs = Happened::NeedsYou {
        text: "Needs STRIPE_KEY".into(),
        sign_in: false,
    };
    meh_testing::until(notification, |its| its.as_ref() == Some(&needs)).await;

    leaves(&remote, &mut news, &mut index).await;
    let refused = remote.gives(thread, request, Some(VALUE)).await;
    let Err(ClientError::Refused { code, message }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(code, ErrorCode::Offline, "{message}");
    comes_back(&mut remote);
    let online = |index: &Index| index.workers[&remote.worker].online;
    until(&mut news, &mut index, online).await;
    let worker = remote.local_device.worker();
    assert!(worker.summary(thread).unwrap().secret.is_some());
    assert_eq!(holds(&remote.net.dir, VALUE), [""; 0].map(PathBuf::from));

    for _ in ["once", "again"] {
        remote.gives(thread, request, Some(VALUE)).await.unwrap();
    }
    for late in [Some("sk_other"), None] {
        let why = refusal(remote.gives(thread, request, late).await);
        assert!(why.contains("already answered or withdrawn"), "{why}");
    }
    let path = remote
        .local_device
        .home()
        .files()
        .secret(thread, "STRIPE_KEY");
    assert_eq!(fs::read_to_string(&path).unwrap(), VALUE);
    assert_eq!(holds(&remote.net.dir, VALUE), std::slice::from_ref(&path));
    let from = remote.app.paired().device;
    let events = worker.after(thread, 0, 100).unwrap();
    let given = events.iter().filter(
        |event| matches!(event.kind, EventKind::SecretGiven { device, .. } if device == from),
    );
    assert_eq!(given.count(), 1);
    let log = remote.app.ask(GetLog::default()).await.unwrap();
    let did = format!("gave a secret to thread {thread}");
    assert!(log.items.iter().any(|it| it.what.starts_with(&did)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_isnt_shown_or_passed_on_and_goes_with_its_thread_or_its_time() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("one").await;
    let request = remote.needs_a_key(thread).await;
    remote.gives(thread, request, Some(VALUE)).await.unwrap();
    let files = remote.local_device.home().files();
    let path = files.secret(thread, "STRIPE_KEY");
    let folder = remote
        .local_device
        .worker()
        .habitat(thread)
        .unwrap()
        .work_dir();
    let link = folder.join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let around = path.with_file_name("../secrets/STRIPE_KEY");
    let is_a_key = "a key you provided";
    let ways = [(&path, is_a_key), (&around, is_a_key), (&link, "outside")];
    for (way, because) in ways {
        let way = way.display().to_string();
        let named = EventKind::Replied {
            id: MessageId::made_at(1),
            content: vec![Block::text(format!("It's in {way}"))],
        };
        let says = remote.local_device.worker().record(thread, named);
        says.await.unwrap();
        let asked = GetFile {
            thread,
            link: way.clone(),
            from: 0,
            mark: String::new(),
            len: None,
        };
        let Err(why) = remote.app.passed(&asked).await else {
            panic!("{way} was shown");
        };
        assert!(why.to_string().contains(because), "{way}: {why}");
        let given = std::slice::from_ref(&way);
        let passed_on = remote
            .local_device
            .collect_transfer_files(thread, given)
            .await;
        let why = passed_on.err().unwrap().text;
        assert!(why.contains("stays in its file"), "{way}: {why}");
    }

    remote.local_device.clean_files().await.unwrap();
    assert!(path.exists(), "its thread still needs it");
    let worker = remote.local_device.worker();
    worker.archive(thread, Archived::ByHand).await.unwrap();
    assert!(!path.exists());
    let left = Hidden(VALUE.to_owned());
    let later = crate::place::now_ms() + 60_000;
    let nobodys = ThreadId::made_at(9);
    let gone = files
        .save_secret(nobodys, "STRIPE_KEY", &left, later)
        .unwrap();
    remote.local_device.forget_old_secrets(later).await.unwrap();
    assert!(!gone.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn named_fallback_never_bypasses_within_or_reads_meh_home() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("one").await;
    let folder = remote
        .local_device
        .worker()
        .habitat(thread)
        .unwrap()
        .work_dir();
    let outside = remote.net.dir.join("outside-key.pem");
    std::fs::write(&outside, "PRIVATE KEY").unwrap();
    std::fs::create_dir_all(folder.join("docs")).unwrap();
    std::os::unix::fs::symlink(&outside, folder.join("docs/readme.md")).unwrap();

    let device_key = remote.local_device.home().0.join("device.key");
    if !device_key.exists() {
        std::fs::write(&device_key, "32-byte-key").unwrap();
    }
    let said = format!(
        "See docs/readme.md, .git/config and [key]({}).",
        device_key.display()
    );
    let named = EventKind::Replied {
        id: MessageId::made_at(1),
        content: vec![Block::text(said)],
    };
    remote
        .local_device
        .worker()
        .record(thread, named)
        .await
        .unwrap();

    for link in [
        "docs/readme.md".to_owned(),
        ".git/config".to_owned(),
        device_key.display().to_string(),
    ] {
        let asked = GetFile {
            thread,
            link: link.clone(),
            from: 0,
            mark: String::new(),
            len: None,
        };
        let Err(why) = remote.app.passed(&asked).await else {
            panic!("{link} should have been refused");
        };
        assert!(why.to_string().contains("outside"), "{link}: {why}");
    }
}
