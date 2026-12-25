mod names;
pub mod odd;
pub mod page;
pub mod pretend;
pub mod report;
mod steps;

use crate::{
    Action, Ask, Call, Drew, Extension, Of, shown,
    strip::without_types,
    wall::{Budget, LONGEST_OF_ALL, MOST_WORK, Now, Ready, Wall},
};
use meh_proto::{
    extension::{Package, TEST},
    ui::pick::Then,
};
use names::Names;
use pretend::{Effects, Host, Known, Need, Pretend};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};
use steps::{Step, in_words, read, rows_in_words};

const ALL_WORK: u64 = 20 * MOST_WORK;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub name: String,
    pub failed: Option<String>,
}

pub struct Kit {
    it: Extension,
    test: Ready,
    unread: Option<String>,
    budget: Arc<Budget>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Sample {
    pub text: String,
    pub data: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Panel,
    Page,
    Settings,
}

impl Part {
    pub fn name(self) -> &'static str {
        match self {
            Self::Panel => "panel",
            Self::Page => "page",
            Self::Settings => "settings",
        }
    }
}

fn that_is_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "does", rename_all = "snake_case")]
enum Tries {
    Glance {
        #[serde(flatten)]
        of: Given,
    },
    Draws {
        #[serde(flatten)]
        of: Given,
        #[serde(default, deserialize_with = "that_is_there")]
        at: Option<Value>,
    },
    Steps {
        #[serde(flatten)]
        of: Given,
        #[serde(default)]
        at: Value,
        data: Value,
        step: Step,
    },
    Runs {
        #[serde(flatten)]
        of: Given,
        action: Value,
    },
    GoesOn {
        answers: Known,
    },
}

#[derive(Deserialize)]
struct Given {
    part: Part,
    #[serde(default)]
    given: Value,
    #[serde(default)]
    has_a_function: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Said {
    Needs {
        needs: Vec<Need>,
    },
    Missing {
        missing: String,
    },
    Glance {
        glance: Value,
    },
    Drew {
        text: String,
        data: Value,
        rows: Vec<String>,
        requests: Vec<String>,
    },
    Opens {
        #[serde(skip_serializing_if = "Option::is_none")]
        opens: Option<Value>,
    },
    Did {
        effects: Effects,
        changes: Value,
    },
}

struct Going<'a> {
    host: Arc<Host<'a>>,
    names: Names,
    run: Pin<Box<dyn Future<Output = Result<Said, String>> + 'a>>,
}

impl Going<'_> {
    fn goes_on(&mut self) -> Option<Result<Said, String>> {
        let ran = self
            .run
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        if let Some(missing) = self.host.is_missing() {
            return Some(Ok(Said::Missing { missing }));
        }
        match ran {
            Poll::Ready(said) => Some(said),
            Poll::Pending => None,
        }
    }
}

impl Kit {
    pub fn of(package: &Package, test: &str) -> Result<Self, String> {
        let it = Self::within(Budget::new(ALL_WORK, *LONGEST_OF_ALL), package, Some(test))?;
        it.unread.clone().map_or(Ok(it), Err)
    }

    fn within(budget: Budget, package: &Package, test: Option<&str>) -> Result<Self, String> {
        let budget = Arc::new(budget);
        Self::around(Self::main(package, &budget)?, budget, test)
    }

    fn main(package: &Package, budget: &Arc<Budget>) -> Result<Extension, String> {
        let mut it = Extension::own(package)?;
        it.ready = Some(it.loads(Some(budget.clone()))?.ready());
        Ok(it)
    }

    fn around(it: Extension, budget: Arc<Budget>, test: Option<&str>) -> Result<Self, String> {
        let loads = |test: &str| {
            let test = without_types(test, TEST)?;
            Wall::around_a_test(&test, &it.code, budget.clone()).map(|its| its.ready())
        };
        let (test, unread) = match test.map(loads) {
            Some(Ok(test)) => (test, None),
            Some(Err(why)) => (loads("").map_err(|_| why.clone())?, Some(why)),
            None => (loads("")?, None),
        };
        Ok(Self {
            it,
            test,
            unread,
            budget,
        })
    }

    fn lacks(&self, part: Part) -> Option<String> {
        self.it.has_parts(&[part.name()]).err()
    }

    fn has(&self) -> Result<Vec<String>, String> {
        shown(&self.runs(&json!({"call": "has"}))?)
    }

    fn samples(&self) -> Result<Map<String, Value>, String> {
        let samples = shown(&self.runs(&json!({"call": "samples"}))?);
        samples.map_err(|_| format!("samples has to be an object ({TEST})"))
    }

    pub fn tests(&self) -> Result<Vec<Ran>, String> {
        let all = self.has()?.into_iter().enumerate().map(|(at, name)| {
            let failed = match self.budget.is_spent() {
                true => Some("It wasn't run: those before it took all the time.".to_owned()),
                false => self.runs(&json!({"call": "test", "at": at})).err(),
            };
            Ran { name, failed }
        });
        Ok(all.collect())
    }

    pub fn sample(&self, part: Part, but: &Value, steps: &Value) -> Result<Sample, String> {
        let call = json!({"call": "sample", "part": part, "but": but, "steps": steps});
        shown(&self.runs(&call)?)
    }

    fn runs(&self, call: &Value) -> Result<String, String> {
        let mut wall = self.test.starts()?;
        let mut going = None;
        let mut now = wall.call(call)?;
        loop {
            now = match now {
                Now::Said(words) => return Ok(words),
                Now::Failed(why) => return Err(why),
                Now::Asks(asks) if asks.is_empty() => return Err("It never finished.".to_owned()),
                Now::Asks(asks) => {
                    let all = asks.into_iter();
                    wall.answers(all.map(|ask| (ask.id, self.tries(&ask.words, &mut going))))?
                }
            };
        }
    }

    fn tries<'a>(&'a self, words: &str, last: &mut Option<Going<'a>>) -> Result<Value, String> {
        let mut going = match shown(words)? {
            Tries::GoesOn { answers } => {
                let going = last.take().ok_or("there's nothing to go on with")?;
                going.host.knows(answers);
                going
            }
            Tries::Draws { of, at } => {
                let at = at.map(|at| Names::of(&mut of.given.clone()).known(at));
                self.starts(of, |part, host| Box::pin(self.draws(part, host, at)))?
            }
            Tries::Runs { of, action } => {
                let action = Names::of(&mut of.given.clone()).known(action);
                self.starts(of, |part, host| Box::pin(self.clicks(part, host, action)))?
            }
            Tries::Glance { of } => self.starts(of, |_, host| Box::pin(self.glances(host)))?,
            Tries::Steps { of, at, data, step } => {
                let names = Names::of(&mut of.given.clone());
                let drawn = read(&data)?;
                let taken = step.takes(of.part, &at, &drawn).or_else(|why| {
                    let step: Step = shown(&names.known(&step).to_string())?;
                    step.takes(of.part, &at, &drawn)
                        .map_err(|_| names.back(&why))
                });
                match taken? {
                    Then::Opens(opens) => return Ok(json!(Said::Opens { opens })),
                    Then::Does(action) => {
                        self.starts(of, |part, host| Box::pin(self.clicks(part, host, action)))?
                    }
                }
            }
        };
        if let Some(said) = going.goes_on() {
            let mut said = json!(said.map_err(|why| going.names.back(&why))?);
            if let Some(names) = going.names.of_real() {
                said["names"] = names;
            }
            return Ok(said);
        }
        let needs = going.host.needs();
        *last = Some(going);
        Ok(json!(Said::Needs { needs }))
    }

    fn starts<'a>(
        &'a self,
        mut of: Given,
        run: impl FnOnce(
            Part,
            Arc<Host<'a>>,
        ) -> Pin<Box<dyn Future<Output = Result<Said, String>> + 'a>>,
    ) -> Result<Going<'a>, String> {
        let names = Names::of(&mut of.given);
        let given = Pretend::read(of.part, of.given)?;
        self.it.forgets();
        let host = Arc::new(Host::of(&self.it, given, of.has_a_function));
        let run = run(of.part, host.clone());
        Ok(Going { host, names, run })
    }

    async fn draws(
        &self,
        part: Part,
        host: Arc<Host<'_>>,
        at: Option<Value>,
    ) -> Result<Said, String> {
        let from_the_start = at.clone().unwrap_or_default();
        let its_at = from_the_start.clone();
        let known = host.given().known_to(&self.it.id)?;
        let call = match (part, &known) {
            (Part::Panel, _) => Call::Panel { at: from_the_start },
            (Part::Settings, _) => Call::Settings { at },
            (Part::Page, pretend::About::Project(_)) => Call::Page { at: from_the_start },
            (Part::Page, _) => Call::PageOfAccount { at: from_the_start },
        };
        let of = self.whose(&known);
        let Drew { said, drawn } = self.it.draw(of, &call, |ask| host.answer(ask)).await?;
        Ok(Said::Drew {
            text: in_words(part, &its_at, &drawn),
            data: shown(&said)?,
            rows: rows_in_words(&drawn.view),
            requests: host.requests(),
        })
    }

    async fn glances(&self, host: Arc<Host<'_>>) -> Result<Said, String> {
        let known = host.given().known_to(&self.it.id)?;
        let (of, asks) = (self.whose(&known), |ask| host.answer(ask));
        let gave = self.it.run(of, &Call::Glance, asks).await?;
        shown::<Option<crate::Glance>>(&gave)?;
        Ok(Said::Glance {
            glance: shown(&gave)?,
        })
    }

    async fn clicks(&self, part: Part, host: Arc<Host<'_>>, action: Value) -> Result<Said, String> {
        let Action { does, about } = Action::of(action)?;
        let known = host.given().known_to(&self.it.id)?;
        let call = match part {
            Part::Settings => Call::ClickInSettings { does, about },
            Part::Panel | Part::Page => Call::Click {
                does,
                about: about.unwrap_or_default(),
            },
        };
        let (of, asks) = (self.whose(&known), |ask: Ask| host.answer(ask));
        self.it.run(of, &call, asks).await?;
        let effects = host.effects();
        effects.are_done()?;
        let changes = effects.change();
        Ok(Said::Did { effects, changes })
    }

    fn whose<'a>(&'a self, known: &'a pretend::About) -> Of<'a> {
        match known {
            pretend::About::Thread(its) => Of::Thread(self.it.its(its)),
            pretend::About::Project(its) => Of::Project(its),
            pretend::About::Account(its) => Of::Account(its),
        }
    }
}

#[cfg(test)]
pub mod ours;
#[cfg(test)]
mod tests;
