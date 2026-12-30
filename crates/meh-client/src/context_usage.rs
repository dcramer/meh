use crate::formatting::tokens;
use meh_proto::thread::Summary;
use serde::Serialize;

const HIGH: u64 = 300_000;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ContextUsage {
    pub says: String,
    pub share: Option<f32>,
    pub is_high: bool,
}

pub fn of_thread(summary: &Summary) -> Option<ContextUsage> {
    let used = summary.context.as_ref().filter(|used| used.tokens > 0)?;
    let window = used.window.filter(|window| *window > 0);
    let short = |n: u64| tokens(n).replace(".00", "");
    let says = match window {
        Some(window) => format!("{} of {}", short(used.tokens), short(window)),
        None => short(used.tokens),
    };
    let high = window.map_or(HIGH, |window| HIGH.min(window / 4 * 3));
    Some(ContextUsage {
        says,
        share: window.map(|window| (used.tokens as f32 / window as f32).min(1.)),
        is_high: used.tokens >= high,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{event::ContextUsed, id::ProfileId};

    fn shown(tokens: u64, window: Option<u64>) -> Option<(String, Option<f32>, bool)> {
        let mut summary = meh_testing::thread_summary("New thread", ProfileId::made_at(1), 1);
        assert_eq!(of_thread(&summary), None);
        summary.context = Some(ContextUsed {
            tokens,
            window,
            model: None,
        });
        of_thread(&summary).map(|its| (its.says, its.share, its.is_high))
    }

    #[test]
    fn it_says_how_full_the_context_is_and_nothing_while_thats_unknown() {
        let says = |tokens, window| shown(tokens, window).map(|its| (its.0, its.1));
        let million = Some(1_000_000);
        assert_eq!(
            says(250_000, million),
            Some(("250k of 1M".into(), Some(0.25)))
        );
        assert_eq!(
            says(1_200_000, million),
            Some(("1.20M of 1M".into(), Some(1.)))
        );
        assert_eq!(says(250_000, None), Some(("250k".into(), None)));
        assert_eq!(says(250_000, Some(0)), Some(("250k".into(), None)));
        assert_eq!(says(0, million), None);
    }

    #[test]
    fn it_stands_out_at_300k_or_three_quarters_of_a_smaller_window() {
        let is_high = |tokens, window| shown(tokens, window).unwrap().2;
        for (window, high) in [
            (None, 300_000),
            (Some(1_000_000), 300_000),
            (Some(200_000), 150_000),
        ] {
            assert!(!is_high(high - 1, window));
            assert!(is_high(high, window));
        }
    }
}
