use super::protocol::Limit;
use meh_proto::quota::{Reading, window_minutes};

const MOST: usize = 16;
const LONGEST: usize = 80;

fn is_plain(text: &str) -> bool {
    (1..=LONGEST).contains(&text.trim().len()) && !text.contains(char::is_control)
}

pub fn read(said: Vec<Limit>, now_ms: u64) -> Result<Vec<Reading>, String> {
    if said.len() > MOST {
        return Err("named too many limits".to_owned());
    }
    let one = |its: Limit| {
        let is_known = window_minutes(&its.window).is_some_and(|minutes| minutes > 0);
        let is_named = is_plain(&its.limit) && its.name.as_deref().is_none_or(is_plain);
        if !is_known || !is_named || !its.used_percent.is_finite() || its.used_percent < 0.0 {
            return Err(format!("named an odd limit: {its:?}"));
        }
        Ok(Reading {
            limit: its.limit,
            name: its.name,
            window: its.window,
            used_percent: its.used_percent,
            resets_at_ms: its.resets_at_ms,
            as_of_ms: now_ms,
        })
    };
    said.into_iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn said(limit: Value) -> Result<Vec<Reading>, String> {
        read(vec![serde_json::from_value(limit).unwrap()], 7)
    }

    #[test]
    fn a_limit_is_only_shown_if_all_of_it_makes_sense() {
        let its = said(json!({"window": "5-hour", "used_percent": 29.5, "resets_at_ms": 9}));
        let its = its.unwrap().remove(0);
        assert!(its.is_general() && its.as_of_ms == 7);
        assert_eq!(its.left_percent(8), Some(70.5));
        for odd in [
            json!({"window": "sprint", "used_percent": 1}),
            json!({"window": "0-hour", "used_percent": 1}),
            json!({"window": "week", "used_percent": -1}),
            json!({"window": "week", "used_percent": 1, "limit": ""}),
            json!({"window": "week", "used_percent": 1, "name": "a\nb"}),
        ] {
            assert!(said(odd.clone()).is_err(), "{odd}");
        }
        let one = json!({"window": "week", "used_percent": 1});
        let one: Limit = serde_json::from_value(one).unwrap();
        assert!(read(vec![one; MOST + 1], 7).is_err());
    }
}
