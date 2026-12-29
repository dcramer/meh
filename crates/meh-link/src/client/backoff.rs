use super::Client;
use std::time::{Duration, Instant};

const STEADY: Duration = Duration::from_secs(30);
const SHORTEST: Duration = Duration::from_millis(100);
const FIRST: Duration = Duration::from_millis(500);
const LONGEST_FOR_AN_APP: Duration = Duration::from_secs(8);
const LONGEST_FOR_A_DEVICE: Duration = Duration::from_secs(30);
const DOUBLES_AT_MOST: u32 = 16;
const SHAKY: u32 = 3;

pub struct ReconnectBackoff {
    longest: Duration,
    tries: u32,
    short_lived: u32,
    since: Option<Instant>,
}

impl ReconnectBackoff {
    fn up_to(longest: Duration) -> Self {
        Self {
            longest,
            tries: 0,
            short_lived: 0,
            since: None,
        }
    }

    pub fn of_an_app() -> Self {
        Self::up_to(LONGEST_FOR_AN_APP)
    }

    pub fn of_a_device() -> Self {
        Self::up_to(LONGEST_FOR_A_DEVICE)
    }

    fn starts_over(&mut self) {
        *self = Self::up_to(self.longest);
    }

    pub fn connected(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }

    fn at_most(&mut self) -> Duration {
        match self.since.take() {
            Some(since) if since.elapsed() >= STEADY => {
                self.starts_over();
                return Duration::ZERO;
            }
            Some(_) => self.short_lived += 1,
            None => {}
        }
        let wait = FIRST * 2_u32.pow(self.tries.min(DOUBLES_AT_MOST));
        self.tries += 1;
        wait.min(self.longest)
    }

    fn next(&mut self) -> Option<Duration> {
        let most = self.at_most();
        (!most.is_zero()).then(|| rand::random_range(SHORTEST..=most))
    }

    pub async fn rests(&mut self) {
        if let Some(wait) = self.next() {
            tokio::time::sleep(wait).await;
        }
    }

    pub async fn wait(&mut self, client: &Client) {
        let Some(wait) = self.next() else {
            return;
        };
        let (mut hints, mut live) = (client.hints(), client.live());
        let is_steady = self.short_lived < SHAKY;
        let came_back = async {
            live.mark_unchanged();
            while live.changed().await.is_ok() {
                if *live.borrow_and_update() != 0 {
                    return;
                }
            }
            std::future::pending().await
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = hints.changed() => self.starts_over(),
            () = came_back, if is_steady => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_longer_each_time_until_a_connection_holds() {
        let mut patience = ReconnectBackoff::of_an_app();
        let mut waits = || patience.at_most().as_millis();
        let first: Vec<_> = (0..6).map(|_| waits()).collect();
        assert_eq!(first, [500, 1000, 2000, 4000, 8000, 8000]);

        patience.connected();
        assert_eq!(patience.at_most(), LONGEST_FOR_AN_APP, "it dropped at once");

        patience.since = Instant::now().checked_sub(STEADY);
        assert_eq!(patience.at_most(), Duration::ZERO, "it had held");
        assert_eq!(patience.at_most(), FIRST, "and then it starts over");
    }

    #[test]
    fn a_device_that_loses_each_link_at_once_ends_up_waiting_half_a_minute() {
        let mut patience = ReconnectBackoff::of_a_device();
        let mut waits = || {
            patience.connected();
            patience.at_most().as_millis()
        };
        let all: Vec<_> = (0..8).map(|_| waits()).collect();
        assert_eq!(all, [500, 1000, 2000, 4000, 8000, 16000, 30000, 30000]);
    }
}
