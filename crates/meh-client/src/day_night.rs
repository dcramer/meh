use crate::formatting;

pub fn is_day(at_ms: u64) -> bool {
    (6..20).contains(&formatting::local(at_ms).hour())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_moon_is_up_from_20_to_6() {
        let midnight = formatting::start_of_day(1_790_000_000_000);
        let at = |hour: u64, minute: u64| is_day(midnight + (hour * 60 + minute) * 60_000);
        assert!(!at(0, 0));
        assert!(!at(5, 59));
        assert!(at(6, 0));
        assert!(at(19, 59));
        assert!(!at(20, 0));
        assert!(!at(23, 59));
    }
}
