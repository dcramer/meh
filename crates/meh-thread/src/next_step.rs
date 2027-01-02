use meh_proto::thread::WaitsForYou;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadInput {
    pub state: RunnerState,
    pub is_behind: bool,
    pub told: DeliveryState,
    pub waiting: Vec<QueuedItem>,
    pub waits_for_you: Option<WaitsForYou>,
    pub interrupts: bool,
    pub next_turn_is_free: bool,
    pub goes_on_for_its_goal: bool,
    pub has_session: bool,
    pub has_place: bool,
    pub account: Account,
    pub is_agent_off: bool,
    pub asks_a_person: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunnerState {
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
pub enum DeliveryState {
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
pub struct QueuedItem {
    pub id: String,
    pub what: ItemKind,
    pub starts: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Message { from_a_person: bool },
    Answer { from_a_person: bool },
    Subthread { is_shown: bool, is_awaited: bool },
    GoOn,
    Goal,
    Lost,
    Past,
    AutoWait,
    Event,
    News,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextStep {
    Rest,
    Wait,
    AskItsSession,
    AskToSignIn,
    LineUp,
    Start {
        items: Vec<String>,
        counts: bool,
        for_its_goal: bool,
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
pub enum PendingOutcome {
    Nothing,
    Held(WaitsForYou),
    Starts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnqueueOutcome {
    Starts,
    Queues,
    Waits(WaitsForYou),
}

impl ItemKind {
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

impl QueuedItem {
    fn waits_for_an_answer(&self) -> bool {
        matches!(self.what, ItemKind::AutoWait | ItemKind::Event)
    }

    #[must_use]
    pub fn changes_its_goal(&self) -> bool {
        self.starts && self.what == ItemKind::Goal
    }

    fn starts_by_itself(&self) -> bool {
        self.starts && self.may_go() && self.what != ItemKind::Goal
    }

    fn may_go(&self) -> bool {
        match self.what {
            ItemKind::Subthread {
                is_shown,
                is_awaited,
            } => is_shown && !is_awaited,
            ItemKind::Past => false,
            _ => true,
        }
    }

    pub(crate) fn is_from_a_person(&self) -> bool {
        self.what.is_from_a_person()
    }

    fn goes_mid_turn(&self) -> bool {
        self.starts || matches!(self.what, ItemKind::Subthread { .. } | ItemKind::Goal)
    }
}

pub fn decide(thread: &ThreadInput) -> NextStep {
    if thread.is_behind {
        return NextStep::Wait;
    }
    let is_put_off = matches!(
        thread.state,
        RunnerState::Paused | RunnerState::SignedOut | RunnerState::Archived
    );
    match thread.told {
        DeliveryState::InDoubt { can_be_asked } => {
            return settle_the_doubt(thread, can_be_asked, is_put_off);
        }
        DeliveryState::Unread if is_put_off => return NextStep::Rest,
        DeliveryState::Unread if may_interrupt(thread) => return NextStep::Interrupt,
        DeliveryState::Asked | DeliveryState::Unread => return NextStep::Wait,
        DeliveryState::Heard => {}
    }
    match thread.state {
        RunnerState::Paused | RunnerState::SignedOut | RunnerState::Archived => NextStep::Rest,
        RunnerState::Preparing | RunnerState::Interrupting | RunnerState::Stopping => {
            NextStep::Wait
        }
        RunnerState::Starting { .. } => match start(thread) {
            NextStep::Start { .. } | NextStep::LineUp => NextStep::Wait,
            ends_the_start => ends_the_start,
        },
        RunnerState::Working { takes_more } => go_mid_turn(thread, takes_more),
        RunnerState::Prepared | RunnerState::Resting | RunnerState::InLine => start(thread),
    }
}

pub fn arrives(mut thread: ThreadInput, what: ItemKind) -> EnqueueOutcome {
    if thread.state == RunnerState::Archived {
        thread.state = RunnerState::Resting;
    }
    let is_message = |item: &QueuedItem| matches!(item.what, ItemKind::Message { .. });
    let is_first = thread.state == RunnerState::Resting && !thread.waiting.iter().any(is_message);
    let (id, starts) = (String::new(), true);
    thread.waiting.push(QueuedItem { id, what, starts });
    match decide(&thread) {
        NextStep::Hold { why, .. } => EnqueueOutcome::Waits(why),
        NextStep::Start { .. } | NextStep::LineUp if is_first => EnqueueOutcome::Starts,
        _ => EnqueueOutcome::Queues,
    }
}

pub fn coming(
    waiting: &[QueuedItem],
    waits_for_you: Option<WaitsForYou>,
    next_turn_is_free: bool,
    goes_on_for_its_goal: bool,
    asks_a_person: bool,
) -> PendingOutcome {
    let starts = waiting.iter().filter(|item| {
        let is_held = item.what == ItemKind::Event && waits_for_you.is_some();
        item.starts_by_itself() && !is_held && !(asks_a_person && item.waits_for_an_answer())
    });
    let whats: Vec<_> = starts.map(|item| item.what).collect();
    let goes_on = next_turn_is_free && whats.contains(&ItemKind::GoOn);
    match waits_for_you {
        _ if whats.is_empty() && !(goes_on_for_its_goal && !asks_a_person) => {
            PendingOutcome::Nothing
        }
        Some(why) if !goes_on => PendingOutcome::Held(why),
        Some(_) | None => PendingOutcome::Starts,
    }
}

#[must_use]
pub fn hears_a_person_next(thread: &ThreadInput) -> bool {
    let is_put_off = matches!(
        thread.state,
        RunnerState::Paused
            | RunnerState::SignedOut
            | RunnerState::Archived
            | RunnerState::Stopping
    );
    let is_held = is_put_off || thread.waits_for_you.is_some();
    let mut starts = thread.waiting.iter().filter(|item| item.starts);
    !is_held && starts.any(|item| item.what.is_a_persons_message())
}

#[must_use]
pub fn may_show_its_question(thread: &ThreadInput) -> bool {
    let is_told = thread.told == DeliveryState::Heard;
    is_told && !thread.is_behind && !hears_a_person_next(thread)
}

fn settle_the_doubt(thread: &ThreadInput, can_be_asked: bool, is_put_off: bool) -> NextStep {
    match thread.account {
        _ if thread.is_agent_off => NextStep::Rest,
        _ if !can_be_asked => NextStep::AskItsSession,
        Account::Ready => NextStep::AskItsSession,
        Account::Unknown => NextStep::Wait,
        Account::SignedOut if is_put_off || thread.waits_for_you.is_some() => NextStep::Rest,
        Account::SignedOut => NextStep::AskToSignIn,
    }
}

fn may_interrupt(thread: &ThreadInput) -> bool {
    let works = matches!(thread.state, RunnerState::Working { .. });
    works && thread.interrupts && thread.waits_for_you.is_none() && !thread.is_agent_off
}

fn go_mid_turn(thread: &ThreadInput, takes_more: bool) -> NextStep {
    let mut items = what_may_go(thread);
    items.retain(|item| item.what != ItemKind::Event);
    if thread.asks_a_person {
        items.retain(|item| item.what != ItemKind::AutoWait);
    }
    if may_interrupt(thread) && items.iter().any(|item| item.starts) {
        return NextStep::Interrupt;
    }
    let goes = takes_more && thread.waits_for_you.is_none() && !thread.is_agent_off;
    if goes && items.iter().any(|item| item.goes_mid_turn()) {
        return NextStep::Steer { items: ids(&items) };
    }
    NextStep::Wait
}

fn start(thread: &ThreadInput) -> NextStep {
    let has_begun = matches!(
        thread.state,
        RunnerState::Prepared | RunnerState::Starting { in_a_turn: true }
    );
    let (waits_for_you, is_free) = (thread.waits_for_you, thread.next_turn_is_free);
    let for_its_goal = thread.goes_on_for_its_goal;
    if coming(
        &thread.waiting,
        waits_for_you,
        is_free,
        for_its_goal,
        thread.asks_a_person,
    ) != PendingOutcome::Starts
    {
        return if has_begun {
            NextStep::EndTurn
        } else {
            NextStep::Rest
        };
    }
    let mut items = what_may_go(thread);
    if thread.asks_a_person && !items.iter().any(|item| item.is_from_a_person()) {
        items.retain(|item| !item.waits_for_an_answer());
    }
    if thread.is_agent_off && has_begun {
        return NextStep::Wait;
    }
    let mut starting = items.iter().filter(|item| item.starts_by_itself());
    if thread.is_agent_off && !for_its_goal && starting.all(|item| item.what == ItemKind::Event) {
        return NextStep::Rest;
    }
    if thread.is_agent_off {
        let (why, items) = (WaitsForYou::AgentOff, ids(&items));
        return NextStep::Hold { why, items };
    }
    if waits_for_you.is_some() {
        items.retain(|item| matches!(item.what, ItemKind::GoOn | ItemKind::Lost));
    }
    let is_from_you = |item: &&QueuedItem| item.is_from_a_person() || item.changes_its_goal();
    let is_asked = thread.next_turn_is_free || items.iter().any(is_from_you);
    let has_a_message = items
        .iter()
        .any(|item| matches!(item.what, ItemKind::Message { .. }));
    let is_its_first = !thread.has_session && has_a_message;
    let counts = !is_asked && !is_its_first;
    if !has_begun {
        if thread.account == Account::Unknown || thread.state == RunnerState::InLine {
            return NextStep::Wait;
        }
        if !thread.has_place {
            return NextStep::LineUp;
        }
    }
    let for_its_goal = !items.iter().any(|item| item.starts);
    let items = ids(&items);
    NextStep::Start {
        items,
        counts,
        for_its_goal,
    }
}

fn what_may_go(thread: &ThreadInput) -> Vec<&QueuedItem> {
    thread.waiting.iter().filter(|item| item.may_go()).collect()
}

fn ids(items: &[&QueuedItem]) -> Vec<String> {
    items.iter().map(|item| item.id.clone()).collect()
}

#[cfg(test)]
mod tests;
