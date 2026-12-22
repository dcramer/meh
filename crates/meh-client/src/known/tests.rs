use super::*;
use meh_link::api::{ErrorCode, devices::GetLoad, usage::GetThreadUsage};
use meh_link::load::LoadReport;
use meh_proto::id::{DeviceId, ThreadId};

const NOW: u64 = 1_797_300_000_000;

fn load() -> Slot<GetLoad> {
    let device = "00000000000000000000000001".parse().unwrap();
    Slot::of(&GetLoad { device })
}

fn report(not_measured: usize) -> LoadReport {
    let mut report = LoadReport::default();
    report.load.cores = not_measured as u32;
    report
}

fn lost() -> ClientError {
    ClientError::Lost
}

fn refused() -> ClientError {
    let (code, message) = (ErrorCode::Refused, "no".into());
    ClientError::Refused { code, message }
}

impl Known {
    fn asks(&self, version: &Version, now_ms: u64) -> Option<u64> {
        match self.wants(&load(), version, now_ms) {
            Next::Ask(number) => Some(number),
            _ => None,
        }
    }

    fn hears(&self, number: u64, version: &Version, cores: usize, now_ms: u64) {
        self.went(
            Went {
                key: load().key,
                number,
                version: version.clone(),
                answer: Ok(Learned::new(report(cores), version.clone(), now_ms)),
            },
            String::new(),
            now_ms,
        );
    }

    fn fails(&self, number: u64, version: &Version, error: ClientError, now_ms: u64) {
        let why = error.to_string();
        let answer = Err(error);
        let (key, version) = (load().key, version.clone());
        let went = Went {
            key,
            number,
            version,
            answer,
        };
        self.went(went, why, now_ms);
    }

    fn cores(&self) -> Option<u32> {
        let seen = self.seen(&load(), true, false);
        seen.answer.map(|report| report.load.cores)
    }

    fn is(&self) -> Is {
        self.seen(&load(), true, false).is
    }
}

#[test]
fn it_shows_what_it_has_and_asks_again_after_every_reconnect() {
    let known = Known::on(&Cache::memory());
    known.is_back();
    let newest = Version::newest();
    assert_eq!((known.cores(), known.is()), (None, Is::Coming));
    let number = known.asks(&newest, NOW).unwrap();
    assert_eq!(known.asks(&newest, NOW), None, "it's on its way");
    known.hears(number, &newest, 8, NOW);
    assert_eq!((known.cores(), known.is()), (Some(8), Is::Current));
    assert_eq!(known.asks(&newest, NOW + 60_000), None, "nothing changed");

    known.is_back();
    assert_eq!((known.cores(), known.is()), (Some(8), Is::Coming));
    let number = known.asks(&newest, NOW + 60_000).unwrap();
    known.hears(number, &newest, 16, NOW + 60_000);
    assert_eq!((known.cores(), known.is()), (Some(16), Is::Current));
}

#[test]
fn whats_known_for_a_version_is_asked_again_only_for_another() {
    let cache = Cache::memory();
    let known = Known::on(&cache);
    known.is_back();
    let (one, two) = (Version::exactly("1"), Version::exactly("2"));
    let number = known.asks(&one, NOW).unwrap();
    known.hears(number, &one, 8, NOW);
    let known = Known::on(&cache);
    known.is_back();
    assert_eq!(
        known.asks(&one, NOW),
        None,
        "it's the same one after a restart"
    );
    assert_eq!((known.cores(), known.is()), (Some(8), Is::Current));
    assert!(known.asks(&two, NOW).is_some());
    assert_eq!(known.cores(), Some(8), "until the new one is there");
}

#[test]
fn what_changes_all_the_time_is_asked_once_a_second_at_most() {
    let known = Known::on(&Cache::memory());
    known.is_back();
    let number = known.asks(&Version::exactly("1"), NOW).unwrap();
    known.hears(number, &Version::exactly("1"), 8, NOW);
    let two = Version::exactly("2");
    let next = known.wants(&load(), &two, NOW + 400);
    assert_eq!(next, Next::Later(600));
    assert!(known.asks(&two, NOW + AT_MOST_EVERY_MS).is_some());
}

#[test]
fn a_lost_question_is_asked_again_sooner_than_a_refused_one() {
    let known = Known::on(&Cache::memory());
    known.is_back();
    let newest = Version::newest();
    let number = known.asks(&newest, NOW).unwrap();
    known.fails(number, &newest, lost(), NOW);
    assert_eq!(known.is(), Is::Unreachable);
    assert_eq!(known.asks(&newest, NOW), None, "it rests");
    let later = NOW + TRIES_AFTER_MS[0];
    let number = known.asks(&newest, later).unwrap();
    known.fails(number, &newest, refused(), later);
    assert_eq!(known.is(), Is::Refused("no".into()));
    assert_eq!(known.asks(&newest, later + TRIES_AFTER_MS[2]), None);
    let number = known.asks(&newest, later + TRIES_AFTER_MS[3]).unwrap();
    assert_eq!(
        known.is(),
        Is::Refused("no".into()),
        "until it says otherwise"
    );
    known.fails(number, &newest, refused(), later);
    known.asks_again(&load());
    assert!(
        known.asks(&newest, later).is_some(),
        "someone wants to know"
    );

    known.is_back();
    assert_eq!(known.is(), Is::Coming, "it may know now");
}

#[test]
fn a_no_to_one_version_doesnt_hold_up_the_next() {
    let known = Known::on(&Cache::memory());
    known.is_back();
    let (one, two) = (Version::exactly("1"), Version::exactly("2"));
    let number = known.asks(&one, NOW).unwrap();
    known.fails(number, &one, refused(), NOW);
    assert_eq!(known.asks(&two, NOW), None, "once a second at most");
    let later = NOW + AT_MOST_EVERY_MS;
    assert_eq!(known.asks(&one, later), None, "it's still a no");
    assert!(known.asks(&two, later).is_some());
}

#[test]
fn what_was_heard_before_a_failure_stays() {
    let known = Known::on(&Cache::memory());
    known.is_back();
    let newest = Version::newest();
    let number = known.asks(&newest, NOW).unwrap();
    known.hears(number, &newest, 8, NOW);
    known.is_back();
    let number = known.asks(&newest, NOW + 5_000).unwrap();
    known.fails(number, &newest, lost(), NOW + 5_000);
    let seen = known.seen(&load(), false, true);
    assert_eq!((seen.at_ms, seen.is), (NOW, Is::Unreachable));
    assert_eq!(known.cores(), Some(8));
}

#[test]
fn an_answer_from_before_it_forgot_is_another_gateways() {
    let cache = Cache::memory();
    let known = Known::on(&cache);
    known.is_back();
    let newest = Version::newest();
    let before = known.asks(&newest, NOW).unwrap();
    known.forget();
    cache.clear();
    assert!(known.asks(&newest, NOW).is_some());
    known.hears(before, &newest, 8, NOW);
    assert_eq!(known.cores(), None);
    assert_eq!(Known::on(&cache).cores(), None);
}

#[test]
fn two_questions_never_share_an_answer() {
    let usage = |number| {
        let thread = ThreadId::made_at(number);
        Slot::of(&GetThreadUsage { thread }).key
    };
    assert_ne!(usage(1), usage(2));
    let device = DeviceId::made_at(1);
    assert_ne!(Slot::of(&GetLoad { device }).key, usage(1));
}

#[test]
fn what_nobody_looks_at_yet_is_asked_once_for_each_connection() {
    let known = Known::on(&Cache::memory());
    known.is_back();
    let number = known.wants_once(&load()).unwrap();
    assert_eq!(known.wants_once(&load()), None, "it's on its way");
    known.fails(number, &Version::newest(), refused(), NOW);
    assert_eq!(known.wants_once(&load()), None, "nobody waits for it");

    known.is_back();
    let number = known.wants_once(&load()).unwrap();
    known.hears(number, &Version::newest(), 8, NOW);
    known.is_back();
    assert_eq!(known.wants_once(&load()), None, "there's one to show");
}
