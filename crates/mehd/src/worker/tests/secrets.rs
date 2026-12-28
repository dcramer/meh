use super::*;
use std::os::unix::fs::PermissionsExt;

const VALUE: &str = "sk_test_worker_9f31c";
const PHONE: &str = "01K0000000000000000000000A";

fn is_asked(kind: &EventKind) -> bool {
    matches!(kind, EventKind::SecretAsked(_))
}

fn is_withdrawn(kind: &EventKind) -> bool {
    matches!(kind, EventKind::SecretWithdrawn { name, .. } if name == "STRIPE_KEY")
}

fn typed(value: &str) -> Option<Hidden> {
    Some(Hidden(value.to_owned()))
}

impl Bench {
    fn keeps_files(self) -> Self {
        let files = Files::new(self.dir.join("files"));
        self.worker.keep_files_in(files);
        self
    }

    async fn needs_a_key(&self, thread: ThreadId) -> Result<()> {
        let (name, why) = ("STRIPE_KEY".to_owned(), "To try a payment.".to_owned());
        self.worker.ask_secret(thread, name, why, 30, None).await
    }

    fn gives(
        &self,
        thread: ThreadId,
        request: SecretRequestId,
        value: Option<Hidden>,
    ) -> impl Future<Output = Result<()>> {
        let device = PHONE.parse().unwrap();
        self.worker.give_secret(thread, request, value, device)
    }

    fn open_request(&self, thread: ThreadId) -> Option<SecretRequestId> {
        let summary = self.worker.summary(thread).unwrap();
        summary.secret.map(|secret| secret.id)
    }

    async fn asked_for_a_key(&mut self) -> (ThreadId, SecretRequestId) {
        let thread = self.thread("one").await;
        self.started().await;
        self.needs_a_key(thread).await.unwrap();
        assert_eq!(self.open_request(thread), None, "its turn isn't over");
        self.finish().await;
        (thread, self.open_request(thread).unwrap())
    }

    fn until_ms(&self, thread: ThreadId) -> u64 {
        let log = self.worker.after(thread, 0, 1000).unwrap().into_iter();
        let given = log.rev().find_map(|event| match event.kind {
            EventKind::SecretGiven { until_ms, .. } => Some(until_ms),
            _ => None,
        });
        given.unwrap()
    }

    fn sweeps(&self, now_ms: u64) {
        let files = Files::new(self.dir.join("files"));
        files.forget_old_secrets(now_ms).unwrap();
    }

    fn key(&self, thread: ThreadId) -> PathBuf {
        let files = Files::new(self.dir.join("files"));
        files.secret(thread, "STRIPE_KEY")
    }
}

#[tokio::test]
async fn a_key_you_give_is_in_a_file_only_you_can_read_and_the_agent_hears_where() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.mark(), Mark::NeedsYou);
    assert_eq!(summary.question, None, "an older app would let you type");
    assert_eq!(summary.said.as_deref(), Some("Needs STRIPE_KEY"));

    let give = |value: &str| bench.gives(thread, request, typed(value));
    assert!(matches!(
        give(" \n").await,
        Err(WorkerError::Refuses(ThreadValidationError::EmptyMessage))
    ));
    let pasted = format!(" {VALUE}\n");
    let (first, same, other) = tokio::join!(give(&pasted), give(VALUE), give("sk_other"));
    first.unwrap();
    same.unwrap();
    assert!(matches!(other, Err(WorkerError::NoSecretRequest)));
    bench.started().await;

    let path = bench.key(thread);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), VALUE);
    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert_eq!(path.parent().unwrap().read_dir().unwrap().count(), 1);
    let heard = bench.fake.heard();
    assert_eq!(heard.len(), 2, "{heard:?}");
    assert!(heard[1].contains(&path.display().to_string()), "{heard:?}");
    assert!(heard[1].contains("after 30 minutes"), "{heard:?}");
    assert!(!heard[1].contains(VALUE), "{heard:?}");
    let log = bench.worker.after(thread, 0, 100).unwrap();
    assert!(!format!("{log:?}").contains(VALUE), "{log:?}");
    let from = |device: &DeviceId| device.to_string() == PHONE;
    let told = path.display().to_string();
    let given = |kind: &EventKind| match kind {
        EventKind::SecretGiven { device, path, .. } => from(device) && *path == told,
        _ => false,
    };
    assert_eq!(bench.times(thread, given), 1);
}

#[tokio::test]
async fn a_request_waits_through_a_restart_and_a_lost_reply_is_no_second_key() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    bench.restart();
    let bench = bench.keeps_files();
    assert_eq!(bench.open_request(thread), Some(request));
    let give = |value| bench.gives(thread, request, typed(value));
    give(VALUE).await.unwrap();

    let mut bench = bench;
    bench.restart();
    let bench = bench.keeps_files();
    let give = |value| bench.gives(thread, request, value);
    give(typed(VALUE)).await.unwrap();
    for late in [typed("sk_other"), None] {
        assert!(matches!(
            give(late).await,
            Err(WorkerError::NoSecretRequest)
        ));
    }
    assert_eq!(std::fs::read_to_string(bench.key(thread)).unwrap(), VALUE);
}

#[tokio::test]
async fn an_agent_hears_that_you_wont_give_it() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    for _ in 0..2 {
        let not_now = bench.gives(thread, request, None);
        not_now.await.unwrap();
    }
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(
        heard.contains("doesn't want to give you STRIPE_KEY"),
        "{heard}"
    );
    assert!(!bench.key(thread).exists());
    let late = bench.gives(thread, request, typed(VALUE));
    assert!(matches!(late.await, Err(WorkerError::NoSecretRequest)));
    assert!(!bench.key(thread).exists());
}

#[tokio::test]
async fn a_message_instead_takes_the_place_of_the_request() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    bench.say_as_a_person(thread, "Leave payments out").await;
    bench.started().await;
    assert_eq!(bench.open_request(thread), None);
    let late = bench.gives(thread, request, typed(VALUE));
    assert!(matches!(late.await, Err(WorkerError::NoSecretRequest)));
    assert!(!bench.key(thread).exists());
}

#[tokio::test]
async fn a_request_you_havent_seen_is_withdrawn_by_what_you_wrote_before() {
    let mut bench = Bench::new().keeps_files();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    bench.needs_a_key(thread).await.unwrap();
    bench.finish().await;
    bench.until(is_withdrawn).await;
    bench.is_settled().await;
    assert_eq!(bench.times(thread, is_asked), 0, "it never shows");
    let heard = bench.fake.heard().pop().unwrap();
    let told = "What you asked for, STRIPE_KEY, is withdrawn. The person wrote this message before \
                they could see it. If you still need it, call user_secret again.";
    assert!(heard.contains(told), "{heard}");
}

#[tokio::test]
async fn an_agent_asks_for_one_thing_at_a_time_and_only_by_a_plain_name() {
    let mut bench = Bench::new().keeps_files();
    let thread = bench.thread("one").await;
    bench.started().await;
    for name in ["", "../meh", "A KEY", "a.new", &"A".repeat(65)] {
        let asked = bench
            .worker
            .ask_secret(thread, name.into(), "".into(), 60, None);
        assert!(matches!(asked.await, Err(WorkerError::NoName)), "{name}");
    }
    for minutes in [0, SecretRequest::MOST_MINUTES + 1] {
        let asked = bench
            .worker
            .ask_secret(thread, "KEY".into(), "".into(), minutes, None);
        let why = asked.await.unwrap_err();
        assert_eq!(why.to_string(), "a secret stays for 1 to 1440 minutes");
    }
    bench.needs_a_key(thread).await.unwrap();
    let again = bench.needs_a_key(thread).await;
    assert!(matches!(again, Err(WorkerError::AlreadyAsking)));
    let question = bench.worker.ask_user(thread, "Which?".into(), vec![], None);
    assert!(matches!(question.await, Err(WorkerError::AlreadyAsking)));
    bench.fake.say(finished(TurnEnd::Failed {
        error: "It broke".into(),
    }));
    let over = |kind: &EventKind| matches!(kind, EventKind::TurnFinished { .. });
    bench.until(over).await;
    assert_eq!(
        bench.times(thread, is_asked),
        0,
        "a failed turn asks nothing"
    );
}

#[tokio::test]
async fn a_key_goes_when_its_thread_is_archived_or_deleted() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    let give = |thread, request| bench.gives(thread, request, typed(VALUE));
    give(thread, request).await.unwrap();
    bench.started().await;
    let folder = bench.key(thread).parent().unwrap().to_owned();
    assert!(folder.exists());
    let archived = bench.worker.archive(thread, Archived::ByHand);
    archived.await.unwrap();
    assert!(!folder.exists());
    let late = bench.gives(thread, request, typed(VALUE));
    assert!(matches!(late.await, Err(WorkerError::NoSecretRequest)));
    assert!(!folder.exists());

    let (open, request) = bench.asked_for_a_key().await;
    let archived = bench.worker.archive(open, Archived::ByHand);
    archived.await.unwrap();
    assert_eq!(bench.open_request(open), None);
    let late = bench.gives(open, request, typed(VALUE));
    assert!(matches!(late.await, Err(WorkerError::NoSecretRequest)));

    let (thread, request) = bench.asked_for_a_key().await;
    let given = bench.gives(thread, request, typed(VALUE));
    given.await.unwrap();
    bench.started().await;
    let folder = bench.key(thread).parent().unwrap().to_owned();
    assert!(folder.exists());
    bench.worker.delete(thread).await.unwrap();
    assert!(!folder.exists());
}

#[tokio::test]
async fn a_new_session_hears_where_the_key_is_while_its_there() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    let given = bench.gives(thread, request, typed(VALUE));
    given.await.unwrap();
    bench.started().await;
    bench.finish().await;
    let past = |path: Option<&Path>| {
        let place = match path {
            Some(path) => format!("STRIPE_KEY, in {}. Don't print it.", path.display()),
            None => "STRIPE_KEY, which is deleted by now. Ask again if you need it".to_owned(),
        };
        format!(
            "You asked the person for a secret: STRIPE_KEY. To try a payment.\n\nThe person gave \
             you: {place}"
        )
    };
    let path = bench.key(thread);
    bench.lose_the_session();
    let mut bench = bench.keeps_files();
    bench.say_as_a_person(thread, "Go on").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains(&past(Some(&path))), "{heard}");
    bench.finish().await;

    let archived = bench.worker.archive(thread, Archived::ByHand);
    archived.await.unwrap();
    bench.lose_the_session();
    let mut bench = bench.keeps_files();
    bench.say_as_a_person(thread, "Once more").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    assert!(heard.contains(&past(None)), "{heard}");
}

#[tokio::test]
async fn a_key_goes_once_its_time_is_over_also_while_the_agent_works() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    let before = now_ms();
    bench.gives(thread, request, typed(VALUE)).await.unwrap();
    bench.started().await;
    let until_ms = bench.until_ms(thread);
    let half_an_hour = 30 * 60_000;
    assert!((before + half_an_hour..=now_ms() + half_an_hour).contains(&until_ms));
    bench.sweeps(until_ms - 1);
    assert!(bench.key(thread).exists());
    bench.sweeps(until_ms);
    assert!(!bench.key(thread).exists());
    assert!(!bench.key(thread).parent().unwrap().exists());
    let summary = bench.worker.summary(thread).unwrap();
    assert_eq!(summary.mark(), Mark::Running);
}

#[tokio::test]
async fn a_newer_key_with_the_same_name_has_its_own_time_also_after_a_restart() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    bench
        .gives(thread, request, typed("sk_first"))
        .await
        .unwrap();
    bench.started().await;
    let first = bench.until_ms(thread);
    meh_testing::until(async || now_ms() + 30 * 60_000, |now| *now > first).await;
    bench.needs_a_key(thread).await.unwrap();
    bench.finish().await;
    let request = bench.open_request(thread).unwrap();
    bench.gives(thread, request, typed(VALUE)).await.unwrap();
    bench.started().await;
    let second = bench.until_ms(thread);
    assert!(second > first);

    bench.restart();
    let bench = bench.keeps_files();
    bench.sweeps(first);
    let kept = std::fs::read_to_string(bench.key(thread));
    assert_eq!(kept.unwrap(), VALUE);
    bench.sweeps(second);
    assert!(!bench.key(thread).exists());
}

#[tokio::test]
async fn a_key_of_several_lines_ends_with_a_newline_the_way_ssh_wants() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    let key = "-----BEGIN KEY-----\nc2stdGVzdA==\n-----END KEY-----";
    for pasted in [key.to_owned(), format!("\n{key}\n\n")] {
        bench.gives(thread, request, typed(&pasted)).await.unwrap();
    }
    let kept = std::fs::read_to_string(bench.key(thread)).unwrap();
    assert_eq!(kept, format!("{key}\n"));
    let another = bench.gives(thread, request, typed("one\ntwo"));
    assert!(matches!(another.await, Err(WorkerError::NoSecretRequest)));
}

#[tokio::test]
async fn what_an_agent_asks_last_takes_the_place_of_what_it_asked_before() {
    let mut bench = Bench::new().keeps_files();
    let thread = bench.thread("one").await;
    bench.started().await;
    let ask = || bench.worker.ask_user(thread, "Which?".into(), vec![], None);
    ask().await.unwrap();
    assert!(bench.finish().await.question.is_some());
    bench.tell(thread, "news").await;
    bench.started().await;
    bench.needs_a_key(thread).await.unwrap();
    let summary = bench.finish().await;
    assert_eq!(summary.question, None);
    assert_eq!(summary.said.as_deref(), Some("Needs STRIPE_KEY"));

    bench.tell(thread, "more").await;
    bench.started().await;
    let ask = || bench.worker.ask_user(thread, "Which?".into(), vec![], None);
    ask().await.unwrap();
    let summary = bench.finish().await;
    assert_eq!(summary.secret, None);
    assert_eq!(summary.said.as_deref(), Some("Which?"));
}

#[tokio::test]
async fn an_archived_thread_asks_for_nothing() {
    let mut bench = Bench::new().keeps_files();
    let thread = bench.thread("one").await;
    bench.started().await;
    let archived = bench.worker.archive(thread, Archived::ByHand);
    archived.await.unwrap();
    let late = bench.needs_a_key(thread).await;
    assert!(matches!(
        late,
        Err(WorkerError::Refuses(ThreadValidationError::TooLate(
            StaleReason::Archived
        )))
    ));
    assert_eq!(bench.times(thread, is_asked), 0);
}

#[tokio::test]
async fn a_key_that_couldnt_be_noted_isnt_left_behind() {
    let mut bench = Bench::new().keeps_files();
    let (thread, request) = bench.asked_for_a_key().await;
    bench.worker.next_write_finds_it_locked();
    let failed = bench.gives(thread, request, typed(VALUE)).await;
    assert!(matches!(failed, Err(WorkerError::Store(_))), "{failed:?}");
    assert!(!bench.key(thread).exists());
    bench.gives(thread, request, typed(VALUE)).await.unwrap();
    assert!(bench.key(thread).exists());
}
