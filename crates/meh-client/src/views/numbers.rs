use meh_proto::ui::Point;

pub fn placed(values: impl IntoIterator<Item = Option<f64>>) -> Vec<Option<f32>> {
    let values: Vec<_> = values.into_iter().collect();
    let most = values.iter().copied().flatten().fold(0., f64::max);
    let most = most.max(f64::MIN_POSITIVE);
    let place = |value: Option<f64>| Some((value? / most).clamp(0., 1.) as f32);
    values.into_iter().map(place).collect()
}

pub fn last_said(trend: &[Point]) -> usize {
    let last = trend.iter().rposition(|point| point.value.is_some());
    last.unwrap_or(trend.len().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_starts_from_zero_and_leaves_a_gap_where_nothing_was() {
        let all = [Some(2.), None, Some(4.), Some(0.)];
        assert_eq!(placed(all), [Some(0.5), None, Some(1.), Some(0.)]);
        assert_eq!(placed([Some(0.), Some(-1.)]), [Some(0.), Some(0.)]);
        assert!(placed([]).is_empty());
    }

    #[test]
    fn the_last_one_with_a_value_is_what_it_says_first() {
        let trend = |all: &[Option<f64>]| -> Vec<Point> {
            let all = all.iter().map(|&value| Point {
                value,
                says: String::new(),
            });
            all.collect()
        };
        assert_eq!(last_said(&trend(&[Some(1.), Some(2.), None])), 1);
        assert_eq!(last_said(&trend(&[None, None])), 1);
        assert_eq!(last_said(&[]), 0);
    }
}
