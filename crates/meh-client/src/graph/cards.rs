use crate::{
    answers::Answers,
    pull_request::Drawn,
    sidebar::{self, Showing},
    subthreads, words,
};
use meh_link::api::{Index, Listed};
use meh_proto::{
    event::Awaited,
    id::{QuestionId, ThreadId},
    thread::{Did, Helper, Needs, Span, Spent, State, Went},
    ui::GraphBox,
};
use serde_json::Value;

const SHORT: usize = 120;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Is {
    #[default]
    Plain,
    Going,
    Asks,
    Failed,
    Waits,
    News,
    Done,
    Stopped,
}

impl Is {
    pub fn is_a_line(self) -> bool {
        matches!(self, Self::News | Self::Done | Self::Stopped)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asks {
    pub question: QuestionId,
    pub whole: String,
    pub choices: Vec<String>,
    pub answered: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub id: String,
    pub below: Option<String>,
    pub thread: Option<ThreadId>,
    pub is_helper: bool,
    pub open: Option<Value>,
    pub title: String,
    pub is: Is,
    pub state: State,
    pub is_working: bool,
    pub says: &'static str,
    pub pr: Option<Drawn>,
    pub text: String,
    pub more: String,
    pub when: String,
    pub steps: Vec<Did>,
    pub asks: Option<Asks>,
    pub spans: Vec<Span>,
    pub until_ms: Option<u64>,
}

impl Card {
    pub fn has_more(&self) -> bool {
        !self.when.is_empty() || !self.more.is_empty() || !self.steps.is_empty()
    }

    pub fn asks_or_says(&self, is_open: bool) -> &str {
        let asks = self.asks.as_ref().map(|asks| asks.whole.as_str());
        let fits = |whole: &&str| is_open || whole.len() <= SHORT && !whole.contains('\n');
        let whole = asks.filter(|whole| !whole.is_empty()).filter(fits);
        whole.unwrap_or(&self.text)
    }

    pub fn aloud(&self) -> String {
        let says = match self.is {
            _ if !self.says.is_empty() => self.says,
            Is::Going => "running",
            Is::Failed => "failed",
            Is::Done => "done",
            _ => "",
        };
        let parts = [self.title.as_str(), says, self.asks_or_says(false)].into_iter();
        let parts = parts.filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join(", ")
    }
}

pub fn cards(
    index: &Index,
    showing: &Showing,
    answers: &Answers,
    boxes: &[GraphBox],
    now_ms: u64,
) -> Vec<Card> {
    let is_alone = boxes.len() == 1;
    let mut cards = vec![];
    for (at, it) in boxes.iter().enumerate() {
        let id = it.id().unwrap_or_else(|| format!("#{at}"));
        let listed = it.thread.and_then(|thread| {
            let listed = index.threads.get(&thread)?;
            Some((thread, listed))
        });
        let Some((thread, listed)) = listed else {
            if it.thread.is_some() {
                continue;
            }
            cards.push(Card {
                id,
                below: it.below.clone(),
                open: it.open.clone(),
                title: it.title.clone(),
                text: it.detail.clone(),
                ..Card::default()
            });
            continue;
        };
        let Some(card) = of_a_thread(index, showing, answers, thread, now_ms) else {
            continue;
        };
        let shows_helpers = is_alone || listed.status.is_running;
        let is_away = card.until_ms.is_some();
        cards.push(Card {
            below: it.below.clone(),
            text: match it.detail.is_empty() || card.asks.is_some() {
                true => card.text.clone(),
                false => it.detail.clone(),
            },
            ..card
        });
        let helpers = listed.summary.lately.helpers.iter();
        let helpers = helpers.filter(|_| shows_helpers);
        cards.extend(helpers.map(|helper| of_a_helper(&id, helper, is_away)));
    }
    cards
}

fn of_a_thread(
    index: &Index,
    showing: &Showing,
    answers: &Answers,
    thread: ThreadId,
    now_ms: u64,
) -> Option<Card> {
    let row = sidebar::in_a_box(index, showing, thread)?;
    let listed = &index.threads[&thread];
    let (summary, status) = (&listed.summary, &listed.status);
    let lately = &summary.lately;
    let is = match row.state {
        State::NeedsYou => Is::Asks,
        State::Failed => Is::Failed,
        State::Working => Is::Going,
        State::Later => Is::Waits,
        State::Unread | State::Quiet if status.went == Went::Failed => Is::Failed,
        State::Unread => Is::News,
        State::Quiet if status.held.is_some() => Is::Stopped,
        State::Quiet => Is::Done,
    };
    let answered = answers.on_its_way(thread).map(|its| its.text.clone());
    let asks = summary
        .question
        .filter(|_| status.needs == Some(Needs::Answer));
    let asks = asks.map(|question| Asks {
        question,
        whole: summary.asked.clone(),
        choices: summary.choices.clone(),
        answered,
    });
    let steps = match is {
        Is::Asks | Is::Waits => vec![],
        _ => lately.steps.clone(),
    };
    let text = match is {
        _ if status.is_away => "Offline".to_owned(),
        Is::Asks => subthreads::asks(listed).unwrap_or_default(),
        Is::Failed => summary.said.clone().unwrap_or_default(),
        Is::Waits => waits_for(index, listed).unwrap_or_else(|| until(listed, row.detail)),
        Is::Going if steps.is_empty() => row.detail,
        _ => String::new(),
    };
    Some(Card {
        id: thread.to_string(),
        thread: Some(thread),
        title: row.title,
        is,
        state: row.state,
        is_working: row.is_working,
        says: row.says,
        pr: row.pr,
        text,
        more: match is {
            Is::News | Is::Done => lately.answer.clone().unwrap_or_default(),
            _ => String::new(),
        },
        when: when(listed, is, now_ms),
        steps,
        asks,
        spans: lately.spans.clone(),
        until_ms: status.is_away.then_some(summary.last_active_ms),
        ..Card::default()
    })
}

fn of_a_helper(thread: &str, helper: &Helper, is_away: bool) -> Card {
    let is_going = helper.is_going() && !is_away;
    let title = match helper.what.is_empty() {
        true => "Helper",
        false => &helper.what,
    };
    let last = helper.steps.iter().filter_map(|did| did.to_ms).max();
    let to_ms = match helper.is_going() {
        true => None,
        false => helper.to_ms.max(last),
    };
    Card {
        id: format!("{thread}/{}", helper.id),
        below: Some(thread.to_owned()),
        is_helper: true,
        title: title.to_owned(),
        is: match is_going {
            true => Is::Going,
            false if helper.failed => Is::Failed,
            false => Is::Done,
        },
        state: if is_going {
            State::Working
        } else {
            State::Quiet
        },
        is_working: is_going,
        steps: helper.steps.clone(),
        spans: vec![Span {
            is: Spent::Working,
            from_ms: helper.from_ms,
            to_ms,
        }],
        ..Card::default()
    }
}

fn waits_for(index: &Index, listed: &Listed) -> Option<String> {
    let summary = &listed.summary;
    let is_over = |thread: &ThreadId| {
        let its = index.threads.get(thread);
        its.is_none_or(|its| its.status.is_over())
    };
    let what = summary.waits.iter().find_map(|wait| match &wait.what {
        Awaited::Threads { threads } => {
            let threads = threads.iter().filter(|thread| !is_over(thread));
            let titles = threads.map(|thread| index.threads[thread].summary.title.clone());
            let titles: Vec<_> = titles.collect();
            (!titles.is_empty()).then(|| words::some(&titles, 3))
        }
        Awaited::Checks => Some("its checks".to_owned()),
        Awaited::Review => Some("a review".to_owned()),
        Awaited::Time | Awaited::Unknown => None,
    });
    what.map(|what| format!("Waits for {what}"))
}

fn until(listed: &Listed, detail: String) -> String {
    match listed.status.goes_on_ms {
        Some(ms) => format!("Until {}", words::clock(ms)),
        None => detail,
    }
}

fn when(listed: &Listed, is: Is, now_ms: u64) -> String {
    let last = listed.summary.lately.spans.last();
    let since = last.map(|span| (span.from_ms, span.to_ms));
    match (is, since) {
        (Is::Going, Some((from, None))) => {
            format!("Working for {}", words::span(now_ms.saturating_sub(from)))
        }
        (Is::Asks, _) => {
            let since = listed.status.needs_since_ms;
            since.map_or_else(String::new, |since| {
                format!("Asked {}", words::ago(since, now_ms))
            })
        }
        (Is::News | Is::Done, Some((_, Some(to)))) => {
            format!("Finished {}", words::ago(to, now_ms))
        }
        (Is::Failed, Some((_, Some(to)))) => format!("Failed {}", words::ago(to, now_ms)),
        (Is::Stopped, Some((_, Some(to)))) => format!("Stopped {}", words::ago(to, now_ms)),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::{
        event::{StepKind, Wait},
        id::WaitId,
        thread::Lately,
    };
    use meh_testing::Pretend as _;

    const NOW: u64 = 60 * 60_000;

    #[test]
    fn a_short_question_is_whole_and_a_long_one_only_once_its_open() {
        let asks = |whole: &str| Card {
            text: "Which?".into(),
            asks: Some(Asks {
                question: QuestionId::made_at(1),
                whole: whole.into(),
                choices: vec![],
                answered: None,
            }),
            ..Card::default()
        };
        let short = asks("It breaks. Which?");
        assert_eq!(short.asks_or_says(false), "It breaks. Which?");
        let long = asks("Which?\n\n- This\n- That");
        assert_eq!(long.asks_or_says(false), "Which?");
        assert_eq!(long.asks_or_says(true), "Which?\n\n- This\n- That");
        assert_eq!(asks("").asks_or_says(true), "Which?");
    }

    fn did(id: &str) -> Did {
        Did {
            id: id.into(),
            kind: StepKind::Edit,
            what: format!("{id}.rs"),
            from_ms: 1,
            to_ms: None,
        }
    }

    fn shown(bench: &Bench, threads: &[ThreadId]) -> Vec<Card> {
        let boxes = threads.iter().map(|thread| GraphBox {
            thread: Some(*thread),
            ..GraphBox::default()
        });
        let boxes: Vec<_> = boxes.collect();
        let showing = Showing::default();
        cards(&bench.index, &showing, &Answers::memory(), &boxes, NOW)
    }

    #[test]
    fn a_question_comes_with_its_answers_and_work_with_its_steps_and_helpers() {
        let mut bench = Bench::new();
        let asks = bench.thread("Cart page", |s| {
            s.question = Some(QuestionId::made_at(1));
            s.said = Some("Which empty state?".into());
            s.choices = vec!["Popular".into(), "None".into()];
        });
        let works = bench.thread("Cart API", |s| {
            s.pretend("running", true);
            s.lately = Lately {
                steps: vec![did("prices")],
                helpers: vec![Helper {
                    id: "h".into(),
                    what: "Find it".into(),
                    from_ms: 1,
                    to_ms: None,
                    failed: false,
                    steps: vec![did("cart")],
                }],
                spans: vec![Span {
                    is: Spent::Working,
                    from_ms: NOW - 5 * 60_000,
                    to_ms: None,
                }],
                answer: None,
            };
        });
        let waits = bench.thread("Checkout", |s| {
            s.waits.push(Wait {
                id: WaitId::made_at(1),
                what: Awaited::Threads {
                    threads: vec![asks, works],
                },
                text: String::new(),
                until_ms: NOW,
            });
        });
        let cards = shown(&bench, &[waits, asks, works]);
        let its: Vec<_> = cards
            .iter()
            .map(|it| (it.is, it.title.as_str(), it.text.as_str()))
            .collect();
        assert_eq!(
            its,
            [
                (Is::Waits, "Checkout", "Waits for Cart page and Cart API"),
                (Is::Asks, "Cart page", "Which empty state?"),
                (Is::Going, "Cart API", ""),
                (Is::Going, "Find it", ""),
            ]
        );
        let choices = cards[1].asks.as_ref().map(|asks| asks.choices.clone());
        assert_eq!(choices.unwrap(), ["Popular", "None"]);
        assert_eq!(cards[2].when, "Working for 5 minutes");
        assert_eq!(cards[2].steps[0].what, "prices.rs");
        assert_eq!(cards[3].below, Some(works.to_string()));
        assert_eq!(cards[2].aloud(), "Cart API, running");
    }

    #[test]
    fn whats_over_says_how_it_went_and_keeps_its_helpers_to_itself_unless_its_alone() {
        let mut bench = Bench::new();
        let lately = |answer: Option<&str>| Lately {
            helpers: vec![Helper {
                id: "h".into(),
                what: String::new(),
                from_ms: 1,
                to_ms: Some(2),
                failed: false,
                steps: vec![],
            }],
            answer: answer.map(str::to_owned),
            ..Lately::default()
        };
        let done = bench.thread("Docs", |s| s.lately = lately(Some("One page.")));
        let failed = bench.thread("Webhooks", |s| {
            s.pretend("failed", true);
            s.said = Some("Overloaded".into());
        });
        let cards = shown(&bench, &[done, failed]);
        assert_eq!(cards.len(), 2);
        assert_eq!(
            (cards[0].is, cards[0].more.as_str()),
            (Is::Done, "One page.")
        );
        let its = (cards[1].is, cards[1].text.as_str());
        assert_eq!(its, (Is::Failed, "Overloaded"), "also once it was read");
        let alone = shown(&bench, &[done]);
        assert_eq!(alone[1].title, "Helper");
        assert_eq!(alone[1].is, Is::Done);
    }

    #[test]
    fn an_extensions_own_box_is_as_it_says() {
        let bench = Bench::new();
        let own = GraphBox {
            title: "Design".into(),
            detail: "Next week".into(),
            open: Some("design".into()),
            ..GraphBox::default()
        };
        let gone = GraphBox {
            thread: Some(ThreadId::made_at(99)),
            ..GraphBox::default()
        };
        let boxes = [own, gone];
        let showing = Showing::default();
        let cards = cards(&bench.index, &showing, &Answers::memory(), &boxes, NOW);
        assert_eq!(cards[0].id, "#0");
        assert_eq!(
            (cards[0].is, cards[0].text.as_str()),
            (Is::Plain, "Next week")
        );
        assert_eq!(cards.len(), 1, "the other's thread was deleted");
    }
}
