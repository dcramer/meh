use super::{ALL_WORK, Kit, LONGEST_OF_ALL, Part, Ran, odd::Odd, pretend::Pretend};
use crate::wall::Budget;
use meh_proto::extension::{Package, Reported, SampledPage, TEST, shortened};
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

#[derive(Default)]
pub struct Checked {
    pub report: Vec<Reported>,
    pub pages: Vec<SampledPage>,
}

impl From<Vec<Reported>> for Checked {
    fn from(report: Vec<Reported>) -> Self {
        Self {
            report,
            ..Self::default()
        }
    }
}

fn title(part: Part, of_an_account: bool) -> &'static str {
    match (part, of_an_account) {
        (Part::Panel, _) => "panel",
        (Part::Page, false) => "page",
        (Part::Page, true) => "page of its account",
        (Part::Settings, _) => "settings",
    }
}

pub fn checks(package: &Package, test: Result<Option<String>, String>) -> Checked {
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
) -> Checked {
    let kit = match Kit::main(package, &budget) {
        Err(_) if !budget.is_spent() => return Checked::default(),
        it => it.and_then(|it| Kit::around(it, budget, test.as_deref())),
    };
    let kit = match kit {
        Ok(kit) => kit,
        Err(why) => return vec![found(TESTS, Err(why))].into(),
    };
    if kit.parts().is_empty() {
        return Checked::default();
    }
    let (samples, broken) = match kit.samples() {
        Ok(samples) => (samples, None),
        Err(why) => (Map::new(), Some(found(SAMPLES, Err(why)))),
    };
    let Checked {
        report: mut all,
        pages,
    } = drawn_with(&samples, broken.is_some(), &kit);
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
    Checked { report: all, pages }
}

fn drawn_with(samples: &Map<String, Value>, are_broken: bool, kit: &Kit) -> Checked {
    let mut all = Checked::default();
    for (part, of) in kit.parts() {
        let of_an_account = of.get("account").is_some();
        let sample = samples.get(part.name()).cloned();
        let drew = sample.map(|its| {
            Pretend::sample(part, its.clone())?;
            let drew = kit.sample(part, &json!({}), &json!([]))?;
            all.pages.extend(kit.page(part, its, &drew)?);
            Ok(drew.text)
        });
        let drew = match (kit.lacks(part).map(Err).or(drew), of_an_account) {
            (Some(drew), _) => drew,
            (None, true) if !are_broken => Err(format!(
                "It isn't beside this thread, so draw it here: give it a sample in {TEST}, as samples.{}.",
                part.name()
            )),
            (None, _) => continue,
        };
        let what = format!("Its {}, with its sample", title(part, of_an_account));
        all.report.push(found(&what, drew));
    }
    all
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
