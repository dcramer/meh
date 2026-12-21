use meh_link::client::Client;
use std::time::{Duration, Instant};

const STEADY: Duration = Duration::from_secs(30);
const SHORTEST: Duration = Duration::from_millis(100);
const FIRST: Duration = Duration::from_millis(500);
const LONGEST: Duration = Duration::from_secs(8);
const SHAKY: u32 = 3;

#[derive(Default)]
pub struct Patience {
    tries: u32,
    short_lived: u32,
    since: Option<Instant>,
}

impl Patience {
    pub fn connected(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }

    fn at_most(&mut self) -> Duration {
        match self.since.take() {
            Some(since) if since.elapsed() >= STEADY => {
                *self = Self::default();
                return Duration::ZERO;
            }
            Some(_) => self.short_lived += 1,
            None => {}
        }
        let wait = FIRST * 2_u32.pow(self.tries.min(4));
        self.tries += 1;
        wait.min(LONGEST)
    }

    pub(super) async fn wait(&mut self, client: &Client) {
        let most = self.at_most();
        if most.is_zero() {
            return;
        }
        let wait = rand::random_range(SHORTEST..=most);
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
            _ = hints.changed() => *self = Self::default(),
            () = came_back, if is_steady => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_longer_each_time_until_a_connection_holds() {
        let mut patience = Patience::default();
        let mut waits = || patience.at_most().as_millis();
        let first: Vec<_> = (0..6).map(|_| waits()).collect();
        assert_eq!(first, [500, 1000, 2000, 4000, 8000, 8000]);

        patience.connected();
        assert_eq!(patience.at_most(), LONGEST, "it dropped at once");

        patience.since = Instant::now().checked_sub(STEADY);
        assert_eq!(patience.at_most(), Duration::ZERO, "it had held");
        assert_eq!(patience.at_most(), FIRST, "and then it starts over");
    }
}
