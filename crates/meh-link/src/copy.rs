use crate::api::profiles::Room;
use meh_proto::formatting::{ago, when};

const HOUR: u64 = 60 * 60_000;

pub fn share_left(percent: f64, window: &str) -> String {
    format!("{percent:.0}% of {window} left")
}

pub fn room(room: &Room, now: u64) -> String {
    match room {
        Room::Left {
            percent,
            window,
            as_of_ms,
            ..
        } => {
            let left = share_left(*percent, window);
            if now.saturating_sub(*as_of_ms) < HOUR {
                left
            } else {
                format!("{left}, {}", ago(*as_of_ms, now))
            }
        }
        Room::Out { until_ms } => format!("Out until {}", when(*until_ms, now)),
        Room::PerUse => "Billed per use".into(),
        Room::Unknown => String::new(),
    }
}

pub const CHECK_ITS_THERE: &str =
    "Check that it's on, and on the same network or VPN as this device";

pub fn sentence(why: &str) -> String {
    let why = why.trim_end_matches('.');
    let end = if why.ends_with(['?', '!']) { "" } else { "." };
    let is_a_host = |word: &str| word.trim_end_matches([',', ':']).contains('.');
    let is_a_path = |word: &str| word.contains('/');
    let is_as_written = |word: &str| word == "meh" || is_a_host(word) || is_a_path(word);
    if why.split(' ').next().is_some_and(is_as_written) {
        return format!("{why}{end}");
    }
    let mut letters = why.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str() + end
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_reads_as_a_sentence_and_a_name_stays_as_its_written() {
        assert_eq!(sentence("sign in again"), "Sign in again.");
        assert_eq!(sentence("It ended. Why?"), "It ended. Why?");
        assert_eq!(sentence("art/gone isn't there"), "art/gone isn't there.");
        assert_eq!(
            sentence("us.acme.dev answered 503"),
            "us.acme.dev answered 503."
        );
        assert_eq!(sentence("meh is stopping"), "meh is stopping.");
        assert_eq!(sentence(""), "");
    }
}
