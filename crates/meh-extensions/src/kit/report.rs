use super::{ALL_WORK, Kit, LONGEST_OF_ALL, Part, Ran, odd::Odd, pretend::Pretend};
use crate::wall::Budget;
use meh_proto::extension::{Package, Reported, TEST, shortened};
use serde_json::{Map, Value, json};
use std::sync::Arc;

const LONGEST: usize = 4000;
const LONGEST_REASON: usize = 600;
const MOST_NAMED: usize = 20;

const SAMPLES: &str = "Samples";
const ODD: &str = "Odd situations";
const TESTS: &str = "Its tests";

fn found(what: &str, says: Result<String, String>) -> Reported {
    let short = |its: String| shortened(&its, LONGEST);
    Reported::found(what, says.map(short).map_err(short))
}

fn counted(all: usize, wrong: Vec<String>) -> Result<(), String> {
    if wrong.is_empty() {
        return Ok(());
    }
    let (failed, more) = (wrong.len(), wrong.len().saturating_sub(MOST_NAMED));
    let named = wrong.into_iter().take(MOST_NAMED);
    let named = named.map(|its| format!("- {}", shortened(&its, LONGEST_REASON)));
    let more = (more > 0).then(|| format!("- and {more} more"));
    let named: Vec<_> = named.chain(more).collect();
    Err(format!("{failed} of {all} failed\n{}", named.join("\n")))
}

fn title(part: Part, of_an_account: bool) -> &'static str {
    match (part, of_an_account) {
        (Part::Panel, _) => "panel",
        (Part::Page, false) => "page",
        (Part::Page, true) => "page of its account",
        (Part::Settings, _) => "settings",
    }
}

pub fn checks(package: &Package, test: Result<Option<String>, String>) -> Vec<Reported> {
    let (test, unread) = match test {
        Ok(test) => (test, None),
        Err(why) => (None, Some(why)),
    };
    let budget = Budget::new(ALL_WORK, *LONGEST_OF_ALL);
    reports(package, (test, unread), Arc::new(budget))
}

pub(super) fn reports(
    package: &Package,
    (test, unread): (Option<String>, Option<String>),
    budget: Arc<Budget>,
) -> Vec<Reported> {
    let kit = match Kit::main(package, &budget) {
        Err(_) if !budget.is_spent() => return vec![],
        it => it.and_then(|it| Kit::around(it, budget, test.as_deref())),
    };
    let kit = match kit {
        Ok(kit) => kit,
        Err(why) => return vec![found(TESTS, Err(why))],
    };
    if kit.parts().is_empty() {
        return vec![];
    }
    let (samples, broken) = match kit.samples() {
        Ok(samples) => (samples, None),
        Err(why) => (Map::new(), Some(found(SAMPLES, Err(why)))),
    };
    let mut all = drawn_with(&samples, broken.is_some(), &kit);
    all.extend(broken);
    let odd = kit.odd(&samples);
    if !odd.is_empty() {
        all.push(found(ODD, in_odd_situations(odd)));
    }
    let tests = match (unread.as_ref().or(kit.unread.as_ref()), test) {
        (Some(why), _) => Err(why.clone()),
        (None, None) => Ok(format!("There are none. Write them in {TEST}.")),
        (None, Some(_)) => kit.tests().and_then(ran),
    };
    all.push(found(TESTS, tests));
    all
}

fn drawn_with(samples: &Map<String, Value>, are_broken: bool, kit: &Kit) -> Vec<Reported> {
    let parts = kit.parts().into_iter().filter_map(|(part, of)| {
        let of_an_account = of.get("account").is_some();
        let sample = samples.get(part.name()).cloned();
        let drew = sample.map(|its| {
            Pretend::sample(part, its)?;
            Ok(kit.sample(part, &json!({}), &json!([]))?.text)
        });
        let drew = match (kit.lacks(part).map(Err).or(drew), of_an_account) {
            (Some(drew), _) => drew,
            (None, _) if are_broken => return None,
            (None, true) => Err(format!(
                "It isn't beside this thread, so draw it here: give it a sample in {TEST}, as samples.{}.",
                part.name()
            )),
            (None, false) => return None,
        };
        let what = format!("Its {}, with its sample", title(part, of_an_account));
        Some(found(&what, drew))
    });
    parts.collect()
}

fn in_odd_situations(all: Vec<Odd>) -> Result<String, String> {
    let wrong = all.iter().filter_map(|Odd { part, when, failed }| {
        Some(format!("{} {when}: {}", part.name(), failed.as_ref()?))
    });
    counted(all.len(), wrong.collect())?;
    Ok(match all.len() {
        1 => "Fine in the only one.".to_owned(),
        many => format!("Fine in all {many}."),
    })
}

fn ran(all: Vec<Ran>) -> Result<String, String> {
    if all.is_empty() {
        return Err(format!("{TEST} has no test(\"…\", …)."));
    }
    let wrong = all
        .iter()
        .filter_map(|Ran { name, failed }| Some(format!("{name}: {}", failed.as_ref()?)));
    counted(all.len(), wrong.collect())?;
    Ok(match all.len() {
        1 => "It passed.".to_owned(),
        many => format!("All {many} passed."),
    })
}
