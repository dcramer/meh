use meh_link::api::usage::TurnUsed;
use meh_proto::{
    event::{Event, EventKind, Usage},
    usage_totals::UsageTotals,
};

const DATE: usize = "20261220".len();

pub(crate) fn told_by_response(turn: &[Event]) -> Option<UsageTotals> {
    let mut all: Option<UsageTotals> = None;
    for event in turn {
        if let EventKind::Responded(response) = &event.kind {
            all.get_or_insert_default().add(&response.clone().into());
        }
    }
    all
}

pub(super) fn is_credible(used: &TurnUsed, told: &UsageTotals) -> bool {
    told.all.total() > 0 && used.usage.all.includes(&told.all)
}

pub(super) fn left_over(
    used: &TurnUsed,
    told: Option<&UsageTotals>,
) -> Vec<(Option<String>, Usage)> {
    let is_known = knows_what_each_model_cost(used);
    let priced = |usage: Usage| Usage {
        cost_micros: usage.cost_micros.filter(|_| is_known),
        ..usage
    };
    let all = used.by_model().into_iter();
    let mut all: Vec<_> = all
        .map(|(model, usage)| (model.map(str::to_owned), priced(usage)))
        .collect();
    let Some(told) = told else {
        return all;
    };
    let is_split = told.knows_the_models()
        && told.by_model.iter().all(|(model, told)| {
            let names = all.iter().map(|(listed, _)| listed.as_deref());
            let its = which(names, model).map(|at| &mut all[at].1);
            its.filter(|usage| usage.includes(told))
                .map(|usage| *usage = usage.since(told))
                .is_some()
        });
    if !is_split {
        let only = only_model(used).filter(|only| {
            let mut named = told.by_model.keys();
            named.all(|model| which([Some(*only)].into_iter(), model).is_some())
        });
        let only = only.map(str::to_owned);
        all = vec![(only, priced(used.usage.all).since(&told.all))];
    }
    all.retain(|(_, usage)| usage.total() > 0 || cost_of(usage).is_some());
    all
}

pub(super) fn only_model(used: &TurnUsed) -> Option<&str> {
    match used.by_model()[..] {
        [(only, _)] => only,
        _ => None,
    }
}

pub(super) fn knows_what_each_model_cost(used: &TurnUsed) -> bool {
    used.by_model()
        .iter()
        .all(|(_, usage)| cost_of(usage).is_some())
}

pub(super) fn cost_of(usage: &Usage) -> Option<f64> {
    let micros = usage.cost_micros.filter(|micros| *micros > 0)?;
    Some(micros as f64 / 1e6)
}

pub(super) fn which<'a>(
    all: impl Iterator<Item = Option<&'a str>> + Clone,
    said: &str,
) -> Option<usize> {
    let is_exact = |listed: &str| listed == said;
    let is_plain = |listed: &str| without_its_kind(listed) == said;
    let is_dated = |listed: &str| {
        is_dated(said, without_its_kind(listed)) || is_dated(without_its_kind(listed), said)
    };
    let ways: [&dyn Fn(&str) -> bool; 3] = [&is_exact, &is_plain, &is_dated];
    for is_it in ways {
        let mut its = all
            .clone()
            .enumerate()
            .filter(|(_, it)| it.is_some_and(is_it));
        if let Some((at, _)) = its.next() {
            return its.next().is_none().then_some(at);
        }
    }
    None
}

fn without_its_kind(listed: &str) -> &str {
    listed.split('[').next().unwrap_or_default()
}

fn is_dated(dated: &str, plain: &str) -> bool {
    let date = dated
        .strip_prefix(plain)
        .and_then(|it| it.strip_prefix('-'));
    date.is_some_and(|it| it.len() == DATE && it.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::{super::tests::used, *};
    use meh_link::api::usage::Ended;

    fn output(output: u64) -> Usage {
        Usage {
            output,
            ..Usage::default()
        }
    }

    fn left(total: &[(&str, u64)], told: &[(&str, u64)]) -> Vec<(Option<String>, u64)> {
        let total: Vec<_> = total
            .iter()
            .map(|(name, it)| (*name, output(*it)))
            .collect();
        let by_model = told
            .iter()
            .map(|(name, it)| ((*name).to_owned(), output(*it)));
        let told = UsageTotals {
            all: output(told.iter().map(|(_, it)| it).sum()),
            by_model: by_model.filter(|(name, _)| !name.is_empty()).collect(),
        };
        let used = used(Ended::Finished, &total);
        let told = Some(&told).filter(|told| is_credible(&used, told));
        let left = left_over(&used, told).into_iter();
        left.map(|(model, usage)| (model, usage.output)).collect()
    }

    #[test]
    fn what_no_response_told_is_left_for_each_model() {
        let of = |model: &str, output| (Some(model.to_owned()), output);
        let both = [("big[1m]", 100), ("small", 9)];
        assert_eq!(left(&both, &[]), [of("big[1m]", 100), of("small", 9)]);
        let dated = [("big-20260101", 70)];
        assert_eq!(left(&both, &dated), [of("big[1m]", 30), of("small", 9)]);
        assert_eq!(left(&both, &[("big", 100)]), [of("small", 9)]);
        assert_eq!(left(&[("big", 5)], &[("big", 5)]), []);
    }

    #[test]
    fn an_exact_name_wins_and_one_that_could_be_either_is_nobodys() {
        let of = |model: &str, output| (Some(model.to_owned()), output);
        let both = [("big[1m]", 100), ("big", 9)];
        assert_eq!(left(&both, &[("big", 9)]), [of("big[1m]", 100)]);
        let dated = [("big-20260101", 100), ("big-20260202", 9)];
        assert_eq!(
            left(&dated, &[("big-20260202", 9)]),
            [of("big-20260101", 100)]
        );
        assert_eq!(left(&dated, &[("big", 9)]), [(None, 100)]);
    }

    #[test]
    fn the_only_model_has_what_no_response_named_a_model_for() {
        let of = |model: &str, output| (Some(model.to_owned()), output);
        assert_eq!(left(&[("big", 9)], &[("", 7)]), [of("big", 2)]);
        assert_eq!(left(&[("big", 9)], &[("big", 3), ("", 4)]), [of("big", 2)]);
    }

    #[test]
    fn it_never_guesses_whose_the_rest_is() {
        let both = [("big", 100), ("small", 9)];
        for told in [("bigger", 70), ("big-fast", 70), ("small", 70), ("", 70)] {
            assert_eq!(left(&both, &[told]), [(None, 39)], "{told:?}");
        }
        assert_eq!(left(&[("big", 9)], &[("bigger", 7)]), [(None, 2)]);
        let too_much = left(&both, &[("big", 110)]);
        assert_eq!(too_much.iter().map(|(_, it)| it).sum::<u64>(), 109);
    }
}
