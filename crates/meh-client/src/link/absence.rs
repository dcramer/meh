use super::{Told, why_away};
use meh_link::client::ClientError;
use std::time::Duration;
use tokio::{sync::mpsc::UnboundedSender, time::Instant};

const UNNOTICED: Duration = Duration::from_secs(8);

pub struct Absence {
    out: UnboundedSender<Told>,
    was_here: bool,
    said: Option<String>,
    due: Option<(Instant, String)>,
    since: Option<Instant>,
    back: Option<Back>,
}

struct Back {
    away: Option<Duration>,
    at: Instant,
    tries: u32,
}

impl Absence {
    pub fn new(out: UnboundedSender<Told>) -> Self {
        Self {
            out,
            was_here: false,
            said: None,
            due: None,
            since: None,
            back: None,
        }
    }

    pub fn is_over(&mut self) {
        self.was_here = true;
        (self.said, self.due) = (None, None);
        let since = self.since.take();
        let back = self.back.get_or_insert_with(|| Back {
            away: since.map(|since| since.elapsed()),
            at: Instant::now(),
            tries: 0,
        });
        back.tries += 1;
        let _ = self.out.send(Told::Reached);
    }

    pub fn has_the_list(&mut self, bytes: u64) {
        let Some(Back { away, at, tries }) = self.back.take() else {
            return;
        };
        let away_ms = away.map(|away| away.as_secs_f64() * 1000.0);
        meh_telemetry::happened("reach the gateway")
            .took(at.elapsed())
            .with("meh.away_ms", away_ms)
            .with("meh.bytes", bytes)
            .with("meh.tries", tries)
            .tell();
    }

    pub fn goes_on(&mut self, error: &ClientError) {
        self.since.get_or_insert_with(Instant::now);
        let why = why_away(error);
        if !self.was_here || self.said.is_some() {
            self.say(why);
            return;
        }
        let since = self.due.take().map(|(at, _)| at);
        self.due = Some((since.unwrap_or_else(|| Instant::now() + UNNOTICED), why));
    }

    pub fn gives_way_to(&mut self, told: Told) {
        (self.said, self.due) = (None, None);
        let _ = self.out.send(told);
    }

    fn say(&mut self, why: String) {
        if self.was_here && self.said.is_none() {
            meh_telemetry::happened("lose the gateway").tell();
        }
        if self.said.as_ref() != Some(&why) {
            let _ = self.out.send(Told::Offline(why.clone()));
            self.said = Some(why);
        }
    }

    pub async fn during<T>(&mut self, what: impl Future<Output = T>) -> T {
        tokio::pin!(what);
        loop {
            let Some((at, why)) = self.due.clone() else {
                return what.await;
            };
            tokio::select! {
                biased;
                done = &mut what => return done,
                () = tokio::time::sleep_until(at) => {
                    self.due = None;
                    self.say(why);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_telemetry::testing::happenings;
    use meh_testing::pretend_it_takes;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    async fn away_for(absence: &mut Absence, seconds: u64) {
        absence.goes_on(&ClientError::Lost);
        let away = pretend_it_takes(Duration::from_secs(seconds));
        absence.during(away).await;
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_long_absence_is_mentioned_and_once() {
        let (out, mut told) = unbounded_channel();
        let mut absence = Absence::new(out);
        away_for(&mut absence, 1).await;
        assert!(told.try_recv().is_ok(), "it was never there");

        let is_back = |told: &mut UnboundedReceiver<Told>| {
            assert!(matches!(told.try_recv(), Ok(Told::Reached)));
        };
        absence.is_over();
        is_back(&mut told);
        away_for(&mut absence, 5).await;
        assert!(told.try_recv().is_err(), "a short drop");
        away_for(&mut absence, 5).await;
        assert!(told.try_recv().is_ok(), "the same absence went on");
        away_for(&mut absence, 60).await;
        assert!(told.try_recv().is_err(), "it was said already");

        absence.is_over();
        is_back(&mut told);
        away_for(&mut absence, 5).await;
        assert!(told.try_recv().is_err(), "a new absence starts over");
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_that_refuses_ends_what_was_said_of_nobody_answering() {
        let (out, mut told) = unbounded_channel();
        let mut absence = Absence::new(out);
        absence.is_over();
        assert!(matches!(told.try_recv(), Ok(Told::Reached)));
        absence.goes_on(&ClientError::Lost);
        absence.gives_way_to(Told::Suspended("suspended".into()));
        assert!(matches!(told.try_recv(), Ok(Told::Suspended(_))));
        absence
            .during(pretend_it_takes(Duration::from_secs(60)))
            .await;
        assert!(told.try_recv().is_err(), "it did answer");

        away_for(&mut absence, 60).await;
        assert!(matches!(told.try_recv(), Ok(Told::Offline(_))));
        absence.gives_way_to(Told::Suspended("suspended".into()));
        assert!(matches!(told.try_recv(), Ok(Told::Suspended(_))));
        away_for(&mut absence, 60).await;
        assert!(matches!(told.try_recv(), Ok(Told::Offline(_))), "again");
    }

    #[test]
    fn coming_back_says_how_long_it_was_away_and_what_the_list_took() {
        let comes_back = async {
            let (out, _told) = unbounded_channel();
            let mut absence = Absence::new(out);
            absence.is_over();
            absence.has_the_list(500);
            absence.has_the_list(900);
            away_for(&mut absence, 60).await;
            absence.is_over();
            away_for(&mut absence, 2).await;
            absence.is_over();
            pretend_it_takes(Duration::from_secs(3)).await;
            absence.has_the_list(700);
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        let told = happenings(|| runtime.block_on(comes_back));
        let [first, lost, back] = &told[..] else {
            panic!("{told:#?}");
        };
        assert_eq!(first["event.name"], "reach the gateway");
        assert!(first["meh.away_ms"].is_null(), "it had just started");
        assert_eq!(lost["event.name"], "lose the gateway");
        let about = |name: &str| back[name].as_f64().unwrap().round() as u64;
        assert_eq!(
            (about("meh.away_ms"), about("meh.took_ms")),
            (60_000, 5_000)
        );
        assert_eq!((about("meh.bytes"), about("meh.tries")), (700, 2));
    }
}
