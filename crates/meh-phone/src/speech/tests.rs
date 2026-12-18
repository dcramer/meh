use super::{engine::Hears, *};
use meh_testing::{soon, until};
use std::{path::PathBuf, sync::mpsc::Receiver};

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

    fn hear(&mut self, samples: &[f32]) -> Result<String, String> {
        let mut seen = self.0.lock().unwrap();
        seen.heard += 1;
        if seen.fails > 0 {
            seen.fails -= 1;
            return Err("the GPU said no".into());
        }
        Ok(format!("{} in all", samples.len()))
    }
}

struct Trial {
    speech: Speech,
    told: UnboundedReceiver<String>,
    seen: Seen,
    home: PathBuf,
    models: Models,
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

const USUAL: Limits = Limits {
    longest: A_WHILE,
    rests_after: A_WHILE,
};

fn trial(has_model: bool, limits: Limits) -> Trial {
    let home = std::env::temp_dir().join(format!("meh-speech-{:x}", rand::random::<u64>()));
    let models = Models::new(&home);
    let model = models.path(LISTENER);
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    if has_model {
        let file = std::fs::File::create(&model).unwrap();
        file.set_len(LISTENER.bytes()).unwrap();
    }
    let seen = Seen::default();
    let (tells, told) = unbounded_channel();
    let sees = seen.clone();
    let speech = Speech::with(
        models.clone(),
        Arc::new(move |said| drop(tells.send(said))),
        &Handle::current(),
        Box::new(move |_| {
            sees.lock().unwrap().open_now += 1;
            Ok(Box::new(Pretends(sees.clone())))
        }),
        limits,
    );
    Trial {
        speech,
        told,
        seen,
        home,
        models,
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
    assert_eq!(it.hear("state").await, "here");
    it.does(&json!({"does": "start", "talk": 1}));
    let so_far = it.talks_until("so_far", 0.5).await;
    assert!(so_far.as_str().unwrap().ends_with("so far"), "{so_far}");
    it.does(&json!({"does": "stop"}));
    let text = it.hear("text").await;
    assert!(text.as_str().unwrap().ends_with("in all"), "{text}");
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
async fn silence_says_meh_cant_hear_you() {
    let mut it = trial(true, USUAL);
    it.does(&json!({"does": "start", "talk": 1}));
    it.talks_until("so_far", 0.0).await;
    it.does(&json!({"does": "stop"}));
    let why = it.hear("failed").await;
    assert!(why.as_str().unwrap().starts_with("meh can't hear you."));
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
    assert_eq!(it.hear("state").await, "off");
    it.does(&json!({"does": "network", "costs": true}));
    it.does(&json!({"does": "download"}));
    assert_eq!(it.hear("state").await, "waits");
    let part = part_of(&it.models.path(LISTENER));
    assert!(part.exists(), "it's remembered for the next start");
    it.does(&json!({"does": "remove"}));
    assert_eq!(it.hear("state").await, "off");
    assert!(!part.exists());
    it.does(&json!({"does": "start", "talk": 1}));
    it.hear("failed").await;
}
