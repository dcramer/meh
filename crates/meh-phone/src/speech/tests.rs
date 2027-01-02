use super::{engine::Hears, *};
use meh_link::resumable_download::part_of;
use meh_testing::{soon, until};
use std::sync::mpsc::Receiver;

const A_WHILE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Sees {
    open_now: usize,
    fails: usize,
    heard: usize,
}

type Seen = Arc<Mutex<Sees>>;

struct Pretends(Seen);

impl Drop for Pretends {
    fn drop(&mut self) {
        self.0.lock().unwrap().open_now -= 1;
    }
}

impl Hears for Pretends {
    fn follow(
        &mut self,
        sounds: &Receiver<Sound>,
        tells: &mut dyn FnMut(Heard),
    ) -> Option<Vec<f32>> {
        let mut all = vec![];
        for sound in sounds {
            match sound {
                Sound::Part(samples) => {
                    all.extend(samples);
                    tells(Heard::SoFar(format!("{} so far", all.len())));
                }
                Sound::End => return Some(all),
            }
        }
        None
    }

    fn hear(&mut self, samples: &[f32], words: &[String]) -> Result<String, String> {
        let mut seen = self.0.lock().unwrap();
        seen.heard += 1;
        if seen.fails > 0 {
            seen.fails -= 1;
            return Err("the GPU said no".into());
        }
        let hints = words.iter().map(|word| format!(", hoping for {word}"));
        Ok(format!(
            "{} in all{}",
            samples.len(),
            hints.collect::<String>()
        ))
    }
}

struct Trial {
    words: YourWords,
    speech: Speech,
    told: UnboundedReceiver<String>,
    seen: Seen,
    home: meh_testing::TestDir,
    models: Models,
}

const USUAL: Limits = Limits {
    longest: A_WHILE,
    rests_after: A_WHILE,
};

fn trial(has_model: bool, limits: Limits) -> Trial {
    let home = meh_testing::TestDir::new();
    if has_model {
        put_the_model_in(&home);
    }
    trial_in(home, limits)
}

fn put_the_model_in(home: &Path) {
    pretend(&Models::new(home), Listener::NemotronUnified);
}

fn pretend(models: &Models, listener: Listener) {
    for (place, bytes) in models.files(listener) {
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        let file = std::fs::File::create(place).unwrap();
        file.set_len(bytes).unwrap();
    }
}

fn trial_in(home: meh_testing::TestDir, limits: Limits) -> Trial {
    trial_with_downloader(home, default_downloader(), limits)
}

fn trial_with_downloader(
    home: meh_testing::TestDir,
    downloader: Downloader,
    limits: Limits,
) -> Trial {
    let seen = Seen::default();
    let (tells, told) = unbounded_channel();
    let sees = seen.clone();
    let words = YourWords::default();
    let speech = Speech::with(
        &home,
        (Arc::new(move |said| drop(tells.send(said))), words.clone()),
        &Handle::current(),
        Box::new(move |_| {
            sees.lock().unwrap().open_now += 1;
            Ok(Box::new(Pretends(sees.clone())))
        }),
        downloader,
        limits,
    );
    Trial {
        words,
        speech,
        told,
        seen,
        models: Models::new(&home),
        home,
    }
}

fn part_about(said: &str, what: &str) -> Option<Value> {
    let said: Value = serde_json::from_str(said).unwrap();
    said.get(what).filter(|it| !it.is_null()).cloned()
}

impl Trial {
    fn does(&self, does: &Value) {
        self.speech.ask(&does.to_string());
    }

    async fn hear(&mut self, what: &str) -> Value {
        let told = &mut self.told;
        soon(async {
            loop {
                let said = told.recv().await.unwrap();
                if let Some(it) = part_about(&said, what) {
                    return it;
                }
            }
        })
        .await
    }

    async fn restarts(self) -> Self {
        let Self {
            speech,
            home,
            mut told,
            ..
        } = self;
        drop(speech);
        soon(async { while told.recv().await.is_some() {} }).await;
        trial_in(home, USUAL)
    }

    async fn choice_after(&mut self, does: &Value) -> Vec<String> {
        self.does(does);
        self.next_choice().await
    }

    async fn next_choice(&mut self) -> Vec<String> {
        let rows = self.hear("engines").await;
        let rows = rows.as_array().unwrap().iter().map(|row| {
            let words = |what: &str| row[what].as_str().unwrap_or_default();
            let tick = if row["is_used"] == true { "in use" } else { "" };
            let words = [words("name"), words("line"), words("size"), tick];
            let words = words.into_iter().filter(|it| !it.is_empty());
            words.collect::<Vec<_>>().join(" | ")
        });
        rows.collect()
    }

    async fn talks_until(&mut self, what: &str, loud: f32) -> Value {
        let (speech, told) = (&self.speech, &mut self.told);
        let heard = until(
            async || {
                speech.pick_up(&[loud; 1600], 16_000);
                let told = std::iter::from_fn(|| told.try_recv().ok());
                told.filter_map(|said| part_about(&said, what)).last()
            },
            Option::is_some,
        );
        heard.await.unwrap()
    }

    async fn sees_the_model_let_go(&self) {
        let open_now = async || self.seen.lock().unwrap().open_now;
        until(open_now, |open_now| *open_now == 0).await;
    }
}

#[tokio::test]
async fn it_writes_while_you_talk_and_all_of_it_when_you_stop() {
    let mut it = trial(true, USUAL);
    assert_eq!(it.next_choice().await, [OFF, &in_use(NEMOTRON)]);
    it.does(&json!({"does": "start", "talk": 1}));
    let so_far = it.talks_until("so_far", 0.5).await;
    assert!(so_far.as_str().unwrap().ends_with("so far"), "{so_far}");
    it.does(&json!({"does": "stop"}));
    let text = it.hear("text").await;
    assert!(text.as_str().unwrap().ends_with("in all"), "{text}");
}

#[tokio::test]
async fn it_listens_for_your_words_and_writes_what_you_meant() {
    let mut state = meh_link::shared::State::default();
    let heard_as = ["Kramer".to_owned()].into();
    let word = meh_link::shared::vocabulary::VocabularyEntry { heard_as };
    state.words.insert("Cramer".into(), word);
    let mut it = trial(true, USUAL);
    *it.words.lock().unwrap() = Vocabulary::of(&state);
    it.does(&json!({"does": "start", "talk": 1}));
    it.talks_until("so_far", 0.5).await;
    it.does(&json!({"does": "stop"}));
    let text = it.hear("text").await;
    assert!(text.as_str().unwrap().ends_with("hoping for Cramer"));
    let asked = json!({"said": "Ask Kramer", "field": ""}).to_string();
    let wrote: Value = serde_json::from_str(&it.speech.write(&asked).unwrap()).unwrap();
    assert_eq!(wrote["field"], "Ask Cramer");
}

#[tokio::test]
async fn what_you_threw_away_is_never_written() {
    let mut it = trial(true, USUAL);
    it.does(&json!({"does": "start", "talk": 1}));
    it.talks_until("so_far", 0.5).await;
    it.does(&json!({"does": "cancel"}));
    it.does(&json!({"does": "start", "talk": 2}));
    it.talks_until("so_far", 0.5).await;
    it.does(&json!({"does": "stop"}));
    it.hear("text").await;
    assert_eq!(it.seen.lock().unwrap().heard, 1, "only the second one");
}

#[tokio::test]
async fn leaving_the_app_keeps_what_you_said_until_you_are_back() {
    let mut it = trial(true, USUAL);
    it.does(&json!({"does": "start", "talk": 1}));
    it.talks_until("so_far", 0.5).await;
    it.does(&json!({"does": "back"}));
    it.sees_the_model_let_go().await;
    assert_eq!(it.seen.lock().unwrap().heard, 0, "there's no GPU there");
    it.does(&json!({"does": "front"}));
    it.hear("text").await;
}

#[tokio::test]
async fn one_error_does_not_lose_what_you_said_and_two_say_why() {
    let mut it = trial(true, USUAL);
    for (talk, fails, what) in [(1, 1, "text"), (2, 2, "failed")] {
        it.seen.lock().unwrap().fails = fails;
        it.does(&json!({"does": "start", "talk": talk}));
        it.talks_until("so_far", 0.5).await;
        it.does(&json!({"does": "stop"}));
        it.hear(what).await;
    }
}

#[tokio::test]
async fn silence_ends_without_words_or_an_error() {
    let mut it = trial(true, USUAL);
    it.does(&json!({"does": "start", "talk": 1}));
    it.talks_until("so_far", 0.0).await;
    it.does(&json!({"does": "stop"}));
    assert_eq!(it.hear("text").await, json!(""));
}

#[tokio::test]
async fn the_model_goes_when_nobody_talks_or_memory_is_short() {
    let rests_after = Duration::from_millis(50);
    for (limits, is_tight) in [
        (
            Limits {
                rests_after,
                ..USUAL
            },
            false,
        ),
        (USUAL, true),
    ] {
        let mut it = trial(true, limits);
        it.does(&json!({"does": "start", "talk": 1}));
        it.talks_until("so_far", 0.5).await;
        it.does(&json!({"does": "stop"}));
        it.hear("text").await;
        if is_tight {
            it.does(&json!({"does": "tight"}));
        }
        it.sees_the_model_let_go().await;
    }
}

#[tokio::test]
async fn it_stops_by_itself_after_the_longest_it_listens() {
    let longest = Duration::from_millis(300);
    let mut it = trial(true, Limits { longest, ..USUAL });
    it.does(&json!({"does": "start", "talk": 1}));
    it.talks_until("text", 0.5).await;
}

#[tokio::test]
async fn the_download_waits_for_wifi_and_can_be_taken_back() {
    let mut it = trial(false, USUAL);
    let nothing_yet = it.next_choice().await;
    it.does(&json!({"does": "network", "costs": true}));
    let picks = json!({"does": "pick", "engine": "nemotron"});
    let waits = it.choice_after(&picks).await;
    assert!(waits[1].starts_with("Nemotron | Waiting for Wi-Fi"));
    let part = part_of(&it.models.path(Listener::NemotronUnified));
    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
    std::fs::write(&part, "half").unwrap();
    let taken_back = it.choice_after(&json!({"does": "dont_get"})).await;
    assert_eq!(taken_back, nothing_yet);
    assert!(!part.exists());
    it.does(&json!({"does": "start", "talk": 1}));
    it.hear("failed").await;
}

const OFF: &str = "Off | Hides the Talk button.";
const APPLE: &str = "Apple | Comes with iOS.";
const NEMOTRON: &str = "Nemotron | More accurate with code and technical terms.";

fn in_use(row: &str) -> String {
    format!("{row} | in use")
}

fn to_get(row: &str) -> String {
    format!("{row} | 485 MB")
}

#[tokio::test]
async fn the_last_one_works_until_the_one_you_picked_is_there() {
    let mut it = trial(false, USUAL);
    it.next_choice().await;
    it.choice_after(&json!({"does": "apple", "state": "here"}))
        .await;
    let waits = it
        .choice_after(&json!({"does": "pick", "engine": "nemotron"}))
        .await;
    let waiting = "Nemotron | Waiting for Wi-Fi | 485 MB";
    assert_eq!(waits, [OFF, &in_use(APPLE), waiting]);
    let mut it = it.restarts().await;
    assert_eq!(
        it.next_choice().await,
        [OFF, waiting],
        "it still wants it after a restart"
    );
    let taken_back = it.choice_after(&json!({"does": "dont_get"})).await;
    assert_eq!(taken_back, [OFF, &to_get(NEMOTRON)]);
}

#[tokio::test]
async fn switching_keeps_what_you_have_and_off_deletes_it_and_lasts() {
    let mut it = trial(true, USUAL);
    assert_eq!(it.next_choice().await, [OFF, &in_use(NEMOTRON)]);
    it.choice_after(&json!({"does": "apple", "state": "here"}))
        .await;
    for (engine, apple, nemotron) in [
        ("nemotron", APPLE.into(), in_use(NEMOTRON)),
        ("apple", in_use(APPLE), NEMOTRON.into()),
    ] {
        let picked = json!({"does": "pick", "engine": engine});
        assert_eq!(it.choice_after(&picked).await, [OFF, &apple, &nemotron]);
    }
    it.does(&json!({"does": "pick", "engine": "off"}));
    assert_eq!(
        it.next_choice().await,
        [&in_use(OFF), APPLE, &to_get(NEMOTRON)]
    );
    assert!(!it.models.has(Listener::NemotronUnified));
    let mut it = it.restarts().await;
    assert_eq!(it.next_choice().await, [in_use(OFF), to_get(NEMOTRON)]);
    it.choice_after(&json!({"does": "apple", "state": "here"}))
        .await;
    it.does(&json!({"does": "pick", "engine": "apple"}));
    assert_eq!(it.hear("used").await, "apple");
}

#[tokio::test]
async fn off_stays_off_until_the_one_you_picked_is_there() {
    let mut it = trial(false, USUAL);
    it.next_choice().await;
    it.choice_after(&json!({"does": "pick", "engine": "off"}))
        .await;
    it.does(&json!({"does": "pick", "engine": "nemotron"}));
    assert_eq!(it.hear("summary").await, "Waiting");
    it.does(&json!({"does": "dont_get"}));
    assert_eq!(it.hear("used").await, "off");
}

#[tokio::test]
async fn the_app_gets_apples_and_the_row_says_how_far_it_is() {
    let mut it = trial(false, USUAL);
    it.next_choice().await;
    it.does(&json!({"does": "network", "costs": false}));
    let missing = json!({"does": "apple", "state": "missing"});
    assert_eq!(
        it.choice_after(&missing).await,
        [OFF, APPLE, &to_get(NEMOTRON)]
    );
    for (does, line) in [
        (
            json!({"does": "pick", "engine": "apple"}),
            "Downloading, 0%",
        ),
        (
            json!({"does": "apple", "state": "getting", "percent": 42}),
            "Downloading, 42%",
        ),
        (
            json!({"does": "apple", "state": "failed", "why": "no room."}),
            "No room.",
        ),
    ] {
        let apple = format!("Apple | {line}");
        assert_eq!(
            it.choice_after(&does).await,
            [OFF, &apple, &to_get(NEMOTRON)]
        );
    }
    it.does(&json!({"does": "apple", "state": "here"}));
    assert_eq!(it.hear("used").await, "apple");
}

fn neural_is(state: &str) -> Value {
    json!({"does": "neural", "state": state, "why": "no plan", "model": "iPhone17,1"})
}

fn nemotron(line: &str) -> String {
    format!("Nemotron | {line}")
}

async fn trial_with_the_neural_one(home: meh_testing::TestDir) -> Trial {
    pretend(&Models::new(&home), Listener::NemotronNeural);
    let mut it = trial_in(home, USUAL);
    it.next_choice().await;
    it
}

#[tokio::test]
async fn nemotron_is_the_neural_one_on_a_phone_that_can_run_it() {
    let mut it = trial(false, USUAL);
    assert_eq!(it.next_choice().await, [OFF, &to_get(NEMOTRON)]);
    let row = format!("{NEMOTRON} | 621 MB");
    assert_eq!(it.choice_after(&neural_is("on")).await, [OFF, &row]);
}

#[tokio::test]
async fn the_neural_one_is_only_used_once_its_loaded_and_says_why_it_isnt() {
    let mut it = trial_with_the_neural_one(meh_testing::TestDir::new()).await;
    it.choice_after(&json!({"does": "apple", "state": "here"}))
        .await;
    let nothing_yet = it.choice_after(&neural_is("on")).await;
    assert_eq!(nothing_yet, [OFF, &in_use(APPLE), NEMOTRON]);
    let picks = json!({"does": "pick", "engine": "nemotron"});
    let loads = nemotron("Getting ready");
    let failed = nemotron("Couldn't load the model.");
    let loading = it.choice_after(&picks).await;
    assert_eq!(loading, [OFF, &in_use(APPLE), &loads]);
    let failing = it.choice_after(&neural_is("failed")).await;
    assert_eq!(failing, [OFF, &in_use(APPLE), &failed]);
    it.does(&json!({"does": "back"}));
    it.does(&json!({"does": "front"}));
    assert_eq!(it.choice_after(&picks).await, loading);
    assert_eq!(
        it.choice_after(&neural_is("here")).await,
        [OFF, APPLE, &in_use(NEMOTRON)]
    );
    let failing = it.choice_after(&neural_is("failed")).await;
    assert_eq!(
        failing,
        [OFF, &in_use(APPLE), &failed],
        "what works takes over"
    );
}

#[tokio::test]
async fn a_neural_one_that_took_the_app_down_isnt_loaded_again_by_itself() {
    let mut it = trial_with_the_neural_one(meh_testing::TestDir::new()).await;
    it.choice_after(&neural_is("on")).await;
    let picks = json!({"does": "pick", "engine": "nemotron"});
    it.choice_after(&picks).await;
    it.choice_after(&neural_is("here")).await;
    it.does(&neural_is("loading"));
    it.does(&json!({"does": "back"}));
    let mut it = it.restarts().await;
    it.next_choice().await;
    let is_used = [OFF, &in_use(NEMOTRON)];
    assert_eq!(it.choice_after(&neural_is("on")).await, is_used);
    it.does(&neural_is("loading"));
    let mut it = it.restarts().await;
    it.next_choice().await;
    let failed = nemotron("meh crashed while loading this model.");
    assert_eq!(it.choice_after(&neural_is("on")).await, [OFF, &failed]);
    let mut it = it.restarts().await;
    it.next_choice().await;
    let later = it.choice_after(&neural_is("on")).await;
    assert_eq!(later, [OFF, NEMOTRON], "nor at any later start");
    let again = it.choice_after(&picks).await;
    assert_eq!(again, [OFF, &nemotron("Getting ready")]);
}

#[tokio::test]
async fn a_phone_that_ran_the_other_nemotron_gets_the_neural_one_instead() {
    let mut it = trial(true, USUAL);
    it.next_choice().await;
    it.does(&json!({"does": "pick", "engine": "nemotron"}));
    let mut it = it.restarts().await;
    assert_eq!(it.next_choice().await, [OFF, &in_use(NEMOTRON)]);
    let waits = nemotron("Waiting for Wi-Fi | 621 MB");
    assert_eq!(it.choice_after(&neural_is("on")).await, [OFF, &waits]);
    assert!(!it.models.has(Listener::NemotronUnified));
    let mut it = it.restarts().await;
    it.next_choice().await;
    let still = it.choice_after(&neural_is("on")).await;
    assert_eq!(still, [OFF, &waits], "it still wants it after a restart");
}

#[tokio::test]
async fn a_nemotron_nobody_picked_or_only_half_of_it_becomes_the_neural_one_too() {
    let waits = [OFF, &nemotron("Waiting for Wi-Fi | 621 MB")];
    for is_whole in [true, false] {
        let mut it = trial(is_whole, USUAL);
        let half = part_of(&it.models.path(Listener::NemotronUnified));
        if !is_whole {
            it.next_choice().await;
            it.choice_after(&json!({"does": "pick", "engine": "nemotron"}))
                .await;
            std::fs::create_dir_all(half.parent().unwrap()).unwrap();
            std::fs::write(&half, "half").unwrap();
            it = it.restarts().await;
        }
        it.next_choice().await;
        assert_eq!(it.choice_after(&neural_is("on")).await, waits);
        let mut it = it.restarts().await;
        assert!(!half.exists());
        it.next_choice().await;
        assert_eq!(it.choice_after(&neural_is("on")).await, waits);
    }
}

#[tokio::test]
async fn another_nemotron_you_left_for_apples_goes_and_nothing_is_downloaded() {
    let mut it = trial(true, USUAL);
    it.next_choice().await;
    it.choice_after(&json!({"does": "apple", "state": "here"}))
        .await;
    it.does(&json!({"does": "pick", "engine": "apple"}));
    let mut it = it.restarts().await;
    it.next_choice().await;
    let left = format!("{NEMOTRON} | 621 MB");
    assert_eq!(it.choice_after(&neural_is("on")).await, [OFF, &left]);
    let apple = json!({"does": "apple", "state": "here"});
    assert_eq!(it.choice_after(&apple).await, [OFF, &in_use(APPLE), &left]);
}

#[tokio::test]
async fn whoever_picked_the_neural_one_while_there_were_two_keeps_it() {
    let home = meh_testing::TestDir::new();
    let kept = json!({"uses": "nemotron_neural", "wants": null, "loads_neural": false});
    std::fs::write(Choice::file(&home), kept.to_string()).unwrap();
    let mut it = trial_with_the_neural_one(home).await;
    let keeps = it.choice_after(&neural_is("on")).await;
    assert_eq!(keeps, [OFF, &in_use(NEMOTRON)]);
}

#[tokio::test]
async fn a_panicking_download_fails_instead_of_stalling_at_zero() {
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let tried = attempts.clone();
    let downloader: Downloader = Box::new(move |models, listener, _tells, _download| {
        let attempt = tried.fetch_add(1, Ordering::AcqRel);
        let models = models.clone();
        Box::pin(async move {
            if attempt == 0 {
                panic!("simulated TLS verifier panic");
            }
            pretend(&models, listener);
            Ok(())
        })
    });
    let mut it = trial_with_downloader(meh_testing::TestDir::new(), downloader, USUAL);
    it.next_choice().await;
    it.does(&json!({"does": "network", "costs": false}));
    let picks = json!({"does": "pick", "engine": "nemotron"});
    let getting = it.choice_after(&picks).await;
    assert_eq!(getting, [OFF, "Nemotron | Downloading, 0% | 485 MB"]);
    let failed = it.next_choice().await;
    assert_eq!(failed, [OFF, "Nemotron | The download broke off. | 485 MB"]);
    it.does(&picks);
    assert_eq!(it.hear("used").await, "nemotron");
    assert_eq!(attempts.load(Ordering::Acquire), 2);
}
