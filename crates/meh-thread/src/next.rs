use meh_proto::thread::WaitsForYou;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub state: State,
    pub is_behind: bool,
    pub told: Told,
    pub waiting: Vec<Item>,
    pub waits_for_you: Option<WaitsForYou>,
    pub interrupts: bool,
    pub next_turn_is_free: bool,
    pub is_out_of_turns: bool,
    pub has_planned: bool,
    pub runs_something: bool,
    pub has_session: bool,
    pub has_place: bool,
    pub account: Account,
    pub is_agent_off: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Resting,
    InLine,
    Preparing,
    Prepared,
    Starting { in_a_turn: bool },
    Working { takes_more: bool },
    Interrupting,
    Stopping,
    Paused,
    SignedOut,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Heard,
    Unread,
    InDoubt { can_be_asked: bool },
    Asked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    Unknown,
    SignedOut,
    Ready,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub what: What,
    pub starts: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Message { from_a_person: bool },
    Answer { from_a_person: bool },
    Subthread { is_shown: bool, is_awaited: bool },
    GoOn,
    Lost,
    Past,
    News,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Rest,
    Wait,
    AskItsSession,
    AskToSignIn,
    LineUp,
    Start {
        items: Vec<String>,
        counts: bool,
    },
    Steer {
        items: Vec<String>,
    },
    Interrupt,
    EndTurn,
    Hold {
        why: WaitsForYou,
        items: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coming {
    Nothing,
    Held(WaitsForYou),
    Starts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    Starts,
    Queues,
    Waits(WaitsForYou),
}

impl What {
    #[must_use]
    pub fn is_a_persons_message(self) -> bool {
        let from_a_person = true;
        self == Self::Message { from_a_person }
    }

    #[must_use]
    pub fn is_from_a_person(self) -> bool {
        let from_a_person = true;
        self.is_a_persons_message() || self == Self::Answer { from_a_person }
    }
}

impl Item {
    fn may_go(&self) -> bool {
        match self.what {
            What::Subthread {
                is_shown,
                is_awaited,
            } => is_shown && !is_awaited,
            What::Past => false,
            _ => true,
        }
    }

    pub(crate) fn is_from_a_person(&self) -> bool {
        self.what.is_from_a_person()
    }

    fn goes_mid_turn(&self) -> bool {
        self.starts || matches!(self.what, What::Subthread { .. })
    }
}

pub fn next(thread: &Thread) -> Next {
    if thread.is_behind {
        return Next::Wait;
    }
    let is_put_off = matches!(
        thread.state,
        State::Paused | State::SignedOut | State::Archived
    );
    match thread.told {
        Told::InDoubt { can_be_asked } => {
            return settle_the_doubt(thread, can_be_asked, is_put_off);
        }
        Told::Unread if is_put_off => return Next::Rest,
        Told::Unread if may_interrupt(thread) => return Next::Interrupt,
        Told::Asked | Told::Unread => return Next::Wait,
        Told::Heard => {}
    }
    match thread.state {
        State::Paused | State::SignedOut | State::Archived => Next::Rest,
        State::Preparing | State::Interrupting | State::Stopping => Next::Wait,
        State::Starting { .. } => match start(thread) {
            Next::Start { .. } | Next::LineUp => Next::Wait,
            ends_the_start => ends_the_start,
        },
        State::Working { takes_more } => go_mid_turn(thread, takes_more),
        State::Prepared | State::Resting | State::InLine => start(thread),
    }
}

pub fn arrives(mut thread: Thread, what: What) -> Arrival {
    if thread.state == State::Archived {
        thread.state = State::Resting;
    }
    let is_message = |item: &Item| matches!(item.what, What::Message { .. });
    let is_first = thread.state == State::Resting && !thread.waiting.iter().any(is_message);
    let (id, starts) = (String::new(), true);
    thread.waiting.push(Item { id, what, starts });
    match next(&thread) {
        Next::Hold { why, .. } => Arrival::Waits(why),
        Next::Start { .. } | Next::LineUp if is_first => Arrival::Starts,
        _ => Arrival::Queues,
    }
}

pub fn coming(
    waiting: &[Item],
    waits_for_you: Option<WaitsForYou>,
    next_turn_is_free: bool,
) -> Coming {
    let starts = waiting.iter().filter(|item| item.starts && item.may_go());
    let whats: Vec<_> = starts.map(|item| item.what).collect();
    let goes_on = next_turn_is_free && whats.contains(&What::GoOn);
    match waits_for_you {
        _ if whats.is_empty() => Coming::Nothing,
        Some(why) if !goes_on => Coming::Held(why),
        Some(_) | None => Coming::Starts,
    }
}

#[must_use]
pub fn hears_a_person_next(thread: &Thread) -> bool {
    let is_put_off = matches!(
        thread.state,
        State::Paused | State::SignedOut | State::Archived | State::Stopping
    );
    let is_held = is_put_off || thread.waits_for_you.is_some();
    let mut starts = thread.waiting.iter().filter(|item| item.starts);
    !is_held && starts.any(|item| item.what.is_a_persons_message())
}

#[must_use]
pub fn may_show_its_question(thread: &Thread) -> bool {
    let is_told = thread.told == Told::Heard;
    is_told && !thread.is_behind && !hears_a_person_next(thread)
}

fn settle_the_doubt(thread: &Thread, can_be_asked: bool, is_put_off: bool) -> Next {
    match thread.account {
        _ if thread.is_agent_off => Next::Rest,
        _ if !can_be_asked => Next::AskItsSession,
        Account::Ready => Next::AskItsSession,
        Account::Unknown => Next::Wait,
        Account::SignedOut if is_put_off || thread.waits_for_you.is_some() => Next::Rest,
        Account::SignedOut => Next::AskToSignIn,
    }
}

fn may_interrupt(thread: &Thread) -> bool {
    let works = matches!(thread.state, State::Working { .. });
    works && thread.interrupts && thread.waits_for_you.is_none() && !thread.is_agent_off
}

fn go_mid_turn(thread: &Thread, takes_more: bool) -> Next {
    let items = what_may_go(thread);
    if may_interrupt(thread) && items.iter().any(|item| item.starts) {
        return Next::Interrupt;
    }
    let goes = takes_more && thread.waits_for_you.is_none() && !thread.is_agent_off;
    if goes && items.iter().any(|item| item.goes_mid_turn()) {
        return Next::Steer { items: ids(&items) };
    }
    Next::Wait
}

fn start(thread: &Thread) -> Next {
    let has_begun = matches!(
        thread.state,
        State::Prepared | State::Starting { in_a_turn: true }
    );
    let (waits_for_you, is_free) = (thread.waits_for_you, thread.next_turn_is_free);
    if coming(&thread.waiting, waits_for_you, is_free) != Coming::Starts {
        return if has_begun {
            Next::EndTurn
        } else if would_begin_another_by_itself(thread) {
            let (why, items) = (WaitsForYou::OutOfTurns, vec![]);
            Next::Hold { why, items }
        } else {
            Next::Rest
        };
    }
    let mut items = what_may_go(thread);
    if thread.is_agent_off && has_begun {
        return Next::Wait;
    }
    if thread.is_agent_off {
        let (why, items) = (WaitsForYou::AgentOff, ids(&items));
        return Next::Hold { why, items };
    }
    if waits_for_you.is_some() {
        items.retain(|item| matches!(item.what, What::GoOn | What::Lost));
    }
    let is_asked = thread.next_turn_is_free || items.iter().any(|item| item.is_from_a_person());
    let has_a_message = items
        .iter()
        .any(|item| matches!(item.what, What::Message { .. }));
    let is_its_first = !thread.has_session && has_a_message;
    let counts = !is_asked && !is_its_first;
    if !has_begun {
        if !is_asked && thread.is_out_of_turns {
            let (why, items) = (WaitsForYou::OutOfTurns, ids(&items));
            return Next::Hold { why, items };
        }
        if thread.account == Account::Unknown || thread.state == State::InLine {
            return Next::Wait;
        }
        if !thread.has_place {
            return Next::LineUp;
        }
    }
    let items = ids(&items);
    Next::Start { items, counts }
}

fn would_begin_another_by_itself(thread: &Thread) -> bool {
    let rests = thread.state == State::Resting && thread.waits_for_you.is_none();
    let has_only_plans = thread.has_planned && !thread.runs_something;
    rests && thread.is_out_of_turns && has_only_plans
}

fn what_may_go(thread: &Thread) -> Vec<&Item> {
    thread.waiting.iter().filter(|item| item.may_go()).collect()
}

fn ids(items: &[&Item]) -> Vec<String> {
    items.iter().map(|item| item.id.clone()).collect()
}

#[cfg(test)]
mod tests;
