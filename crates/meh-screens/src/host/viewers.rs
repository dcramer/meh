use super::rate_control::{BitrateStep, FrameAck, RateControl, STALLS_AFTER};
use meh_link::api::Drew;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    sync::Notify,
    time::{Instant, sleep_until},
};

const NOTICEABLE: f64 = 0.1;
const BITS_OF_PICTURE: f64 = 8. * 3. / 4.;

type Tells = Box<dyn Fn(Option<u64>) -> bool + Send + Sync>;

pub struct Viewers {
    all: Mutex<HashMap<u64, Arc<Viewer>>>,
    unpaced: Mutex<usize>,
    told: Mutex<Option<u64>>,
    steps: BitrateStep,
    tells: Tells,
}

struct Viewer {
    pace: Mutex<RateControl>,
    drew: Notify,
}

pub struct Viewing {
    viewers: Arc<Viewers>,
    its: Option<(u64, Arc<Viewer>)>,
}

impl Viewers {
    pub fn new(
        steps: BitrateStep,
        tells: impl Fn(Option<u64>) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            all: Mutex::default(),
            unpaced: Mutex::default(),
            told: Mutex::default(),
            steps,
            tells: Box::new(tells),
        }
    }

    pub fn joins(self: &Arc<Self>, watch: Option<u64>) -> Option<Viewing> {
        let its = match watch {
            Some(watch) => {
                let mut all = self.all.lock().unwrap();
                if all.contains_key(&watch) {
                    return None;
                }
                let viewer = Arc::new(Viewer {
                    pace: Mutex::new(RateControl::new(Instant::now(), self.steps)),
                    drew: Notify::new(),
                });
                all.insert(watch, viewer.clone());
                Some((watch, viewer))
            }
            None => {
                *self.unpaced.lock().unwrap() += 1;
                None
            }
        };
        self.tells_what_fits();
        Some(Viewing {
            viewers: self.clone(),
            its,
        })
    }

    pub fn drew(&self, drew: Drew) -> bool {
        let viewer = self.all.lock().unwrap().get(&drew.watch).cloned();
        let Some(viewer) = viewer else {
            return false;
        };
        let drawn = FrameAck {
            number: drew.number,
            ago: Duration::from_millis(drew.ago_ms),
        };
        if viewer.pace().drew(&drawn, Instant::now()) {
            viewer.drew.notify_one();
            self.tells_what_fits();
        }
        true
    }

    fn tells_what_fits(&self) {
        if self.is_left_alone() {
            return;
        }
        let mut told = self.told.lock().unwrap();
        let fits = self.fits();
        let is_the_same = match (*told, fits) {
            (Some(told), Some(fits)) => told.abs_diff(fits) as f64 <= told as f64 * NOTICEABLE,
            (told, fits) => told == fits,
        };
        if !is_the_same && (self.tells)(fits) {
            *told = fits;
        }
    }

    fn is_left_alone(&self) -> bool {
        *self.unpaced.lock().unwrap() == 0 && self.all.lock().unwrap().is_empty()
    }

    fn fits(&self) -> Option<u64> {
        if *self.unpaced.lock().unwrap() > 0 {
            return None;
        }
        let all = self.all.lock().unwrap();
        let mut most = None;
        for viewer in all.values() {
            most = Some(viewer.pace().fits()?.max(most.unwrap_or_default()));
        }
        most.map(|bytes| (bytes * BITS_OF_PICTURE) as u64)
    }
}

impl Viewer {
    fn pace(&self) -> MutexGuard<'_, RateControl> {
        self.pace.lock().unwrap()
    }
}

impl Viewing {
    pub fn is_paced(&self) -> bool {
        self.its.is_some()
    }

    pub fn has_room(&self, bytes: usize) -> bool {
        let its = self.its.as_ref();
        its.is_none_or(|(_, viewer)| viewer.pace().has_room(bytes))
    }

    pub fn is_clear(&self) -> bool {
        let its = self.its.as_ref();
        its.is_none_or(|(_, viewer)| viewer.pace().is_clear())
    }

    pub fn waits_since(&self, number: u64) -> Duration {
        let its = self.its.as_ref();
        its.map_or(Duration::ZERO, |(_, viewer)| {
            viewer.pace().waits_since(number, Instant::now())
        })
    }

    pub fn is_out(&self, number: u64) -> bool {
        let its = self.its.as_ref();
        its.is_some_and(|(_, viewer)| viewer.pace().is_out(number))
    }

    pub fn sends(&self, number: u64, bytes: usize) {
        if let Some((_, viewer)) = &self.its {
            viewer.pace().sent(number, bytes, Instant::now());
        }
    }

    pub async fn drew(&self) {
        match &self.its {
            Some((_, viewer)) => viewer.drew.notified().await,
            None => std::future::pending().await,
        }
    }

    pub async fn stalls(&self) {
        let Some((_, viewer)) = &self.its else {
            return std::future::pending().await;
        };
        loop {
            let at = viewer.pace().stalls_at();
            let Some(at) = at.filter(|at| *at <= Instant::now()) else {
                let looks_again = Instant::now() + STALLS_AFTER;
                sleep_until(at.unwrap_or(looks_again).min(looks_again)).await;
                continue;
            };
            tracing::info!(late_s = at.elapsed().as_secs(), "a viewer went quiet");
            return;
        }
    }
}

impl Drop for Viewing {
    fn drop(&mut self) {
        let Some((watch, viewer)) = self.its.take() else {
            *self.viewers.unpaced.lock().unwrap() -= 1;
            self.viewers.tells_what_fits();
            return;
        };
        self.viewers.all.lock().unwrap().remove(&watch);
        self.viewers.tells_what_fits();
        let went = viewer.pace().went();
        if went.drawn > 0 {
            tracing::info!(
                sent = went.sent,
                drawn = went.drawn,
                usual_ms = went.usual_ms,
                late_ms = went.late_ms,
                most_late_ms = went.most_late_ms,
                kbit_s = went.kbit_s,
                room_kb = went.room_kb,
                "watched a screen"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::ready, pin::pin};
    use tokio::time::{advance, pause};

    const PICTURE: usize = 50_000;
    const SENT_EACH: u32 = 50;
    const QUICK: f64 = PICTURE as f64 * 10. * BITS_OF_PICTURE;

    struct Watched {
        viewers: Arc<Viewers>,
        told: Arc<Mutex<Vec<Option<u64>>>>,
    }

    impl Watched {
        fn new() -> Self {
            pause();
            let told: Arc<Mutex<Vec<_>>> = Arc::default();
            let hears = told.clone();
            let viewers = Viewers::new(BitrateStep::PICTURES, move |fits| {
                hears.lock().unwrap().push(fits);
                true
            });
            Self {
                viewers: Arc::new(viewers),
                told,
            }
        }

        fn drew(&self, watch: u64, number: u32) {
            self.viewers.drew(Drew {
                watch,
                number: number.into(),
                ago_ms: 0,
            });
        }

        async fn queues(&self, all: &[(u64, &Viewing, u32)]) {
            for step in 1..40 {
                for (watch, viewing, each_takes) in all {
                    viewing.sends(step.into(), PICTURE);
                    let at = step * SENT_EACH;
                    if at.is_multiple_of(*each_takes) {
                        self.drew(*watch, at / each_takes);
                    }
                }
                advance(Duration::from_millis(SENT_EACH.into())).await;
            }
        }

        fn last(&self) -> Option<f64> {
            let told = self.told.lock().unwrap();
            told.last().copied().flatten().map(|bits| bits as f64)
        }
    }

    #[tokio::test]
    async fn what_fits_is_what_the_quickest_who_watches_gets() {
        let its = Watched::new();
        let slow = its.viewers.joins(Some(1)).unwrap();
        let quick = its.viewers.joins(Some(2)).unwrap();
        its.queues(&[(1, &slow, 200), (2, &quick, 100)]).await;
        let fits = its.last().unwrap();
        assert!((QUICK / 2. ..QUICK).contains(&fits), "{fits} of {QUICK}");
        drop(quick);
        let less = its.last().unwrap();
        assert!(less < QUICK / 2., "{less} of {QUICK}");
        let unpaced = its.viewers.joins(None).unwrap();
        assert_eq!(its.last(), None);
        drop(unpaced);
        assert_eq!(its.last(), Some(less));
        drop(slow);
        assert_eq!(its.last(), Some(less), "nobody is left to say more");
        assert!(its.viewers.joins(Some(1)).is_some(), "its name is free");
        assert_eq!(its.last(), None, "somebody else may be quicker");
    }

    #[tokio::test]
    async fn a_small_picture_isnt_given_as_long_as_the_large_one_before_it() {
        let its = Watched::new();
        let viewing = its.viewers.joins(Some(1)).unwrap();
        viewing.sends(1, 8_000_000);
        let mut stalls = pin!(viewing.stalls());
        tokio::select! {
            biased;
            () = &mut stalls => panic!("it's still on its way"),
            () = ready(()) => {}
        }
        advance(Duration::from_secs(1)).await;
        its.drew(1, 1);
        viewing.sends(2, 1000);
        for _ in 0..2 {
            advance(STALLS_AFTER).await;
            tokio::select! {
                biased;
                () = &mut stalls => return,
                () = ready(()) => {}
            }
        }
        panic!("the small one has had its time");
    }
}
