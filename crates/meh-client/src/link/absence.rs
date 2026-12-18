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
}

impl Absence {
    pub fn new(out: UnboundedSender<Told>) -> Self {
        Self {
            out,
            was_here: false,
            said: None,
            due: None,
        }
    }

    pub fn is_over(&mut self) {
        self.was_here = true;
        (self.said, self.due) = (None, None);
    }

    pub fn goes_on(&mut self, error: &ClientError) {
        let why = why_away(error);
        if !self.was_here || self.said.is_some() {
            self.say(why);
            return;
        }
        let since = self.due.take().map(|(at, _)| at);
        self.due = Some((since.unwrap_or_else(|| Instant::now() + UNNOTICED), why));
    }

    fn say(&mut self, why: String) {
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
    use meh_testing::pretend_it_takes;
    use tokio::sync::mpsc::unbounded_channel;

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

        absence.is_over();
        away_for(&mut absence, 5).await;
        assert!(told.try_recv().is_err(), "a short drop");
        away_for(&mut absence, 5).await;
        assert!(told.try_recv().is_ok(), "the same absence went on");
        away_for(&mut absence, 60).await;
        assert!(told.try_recv().is_err(), "it was said already");

        absence.is_over();
        away_for(&mut absence, 5).await;
        assert!(told.try_recv().is_err(), "a new absence starts over");
    }
}
