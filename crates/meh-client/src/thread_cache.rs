use crate::{
    link::{Asked, Link},
    local::{
        Items, LocalStore, LogOf, Logged, Packed,
        collections::{Conversations, Icons, Picture, Pictures, Previews, SavedWidgets, Widgets},
    },
};
use meh_link::{
    api::{
        ErrorCode, Index, Listed, TurnPage,
        threads::{GetVersion, ListTurns, Version},
    },
    client::ClientError,
    icons::sum_of,
};
use meh_proto::{
    cards::Kind,
    compact_events::{Turn, outline},
    content::Data,
    event::{Event, EventKind},
    id::{MessageId, QuestionId, SecretRequestId, ThreadId},
    thread::{ApplyError, Summary},
    widget::Widget,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::Semaphore;

mod downloads;

use downloads::Downloads;
pub use downloads::{Holds, Mark, Now, Which};

const AT_ONCE: usize = 2;
const NEWEST_TURNS: usize = 5;
pub const TURNS_AT_FIRST: usize = 30;
pub const OLDER_TURNS: usize = 100;
pub const INITIAL_EVENTS: usize = 250;
const LOCAL_OLDER_EVENTS: usize = 300;
const MAX_RAW_READ_ON_OPEN: usize = 1_500;
const MAX_RAW_READ_PER_OLDER: usize = 1_500;
const EARLY: usize = 200;
const PREVIEWS_AT_ONCE: usize = 6;
const THREADS_WITH_PREVIEWS: usize = 20;
const PREVIEWS_OF_EACH: usize = 8;

fn flatten_chunks(mut chunks: Vec<Vec<Event>>) -> Vec<Event> {
    chunks.reverse();
    let total: usize = chunks.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(total);
    for mut chunk in chunks {
        out.append(&mut chunk);
    }
    out
}

struct OpenNeeds {
    seen_finished: bool,
    in_steps: bool,
    estimated_outlined: usize,
    need_question: Option<QuestionId>,
    need_secret: Option<SecretRequestId>,
    need_delivered_messages: Vec<MessageId>,
    need_delivered_answers: Vec<QuestionId>,
}

impl OpenNeeds {
    fn new(summary: &Summary) -> Self {
        Self {
            seen_finished: false,
            in_steps: false,
            estimated_outlined: 0,
            need_question: summary.question,
            need_secret: summary.secret.as_ref().map(|req| req.id),
            need_delivered_messages: Vec::new(),
            need_delivered_answers: Vec::new(),
        }
    }

    fn observe(&mut self, chunk: &[Event]) {
        for event in chunk.iter().rev() {
            if !self.seen_finished {
                self.estimated_outlined += 1;
            } else if matches!(event.kind, EventKind::Step(_)) {
                if !self.in_steps {
                    self.estimated_outlined += 1;
                    self.in_steps = true;
                }
            } else {
                self.in_steps = false;
                self.estimated_outlined += 1;
            }
            match &event.kind {
                EventKind::TurnFinished { .. } => {
                    self.seen_finished = true;
                    self.in_steps = false;
                }
                EventKind::Delivered { messages, answers } if !self.seen_finished => {
                    for mid in messages {
                        if !self.need_delivered_messages.contains(mid) {
                            self.need_delivered_messages.push(*mid);
                        }
                    }
                    for qid in answers {
                        if !self.need_delivered_answers.contains(qid) {
                            self.need_delivered_answers.push(*qid);
                        }
                    }
                }
                EventKind::Asked { id, .. } => {
                    if self.need_question == Some(*id) {
                        self.need_question = None;
                    }
                    self.need_delivered_answers.retain(|qid| qid != id);
                }
                EventKind::SecretAsked(req) if self.need_secret == Some(req.id) => {
                    self.need_secret = None;
                }
                EventKind::UserMessage { id, .. } => {
                    self.need_delivered_messages.retain(|mid| mid != id);
                }
                _ => {}
            }
        }
    }

    fn missing_state(&self) -> bool {
        !self.seen_finished
            || self.need_question.is_some()
            || self.need_secret.is_some()
            || !self.need_delivered_messages.is_empty()
            || !self.need_delivered_answers.is_empty()
    }
}

fn count_chunk_outlined(chunk: &[Event], in_steps: &mut bool) -> usize {
    let mut count = 0usize;
    for event in chunk.iter().rev() {
        if matches!(event.kind, EventKind::Step(_)) {
            if !*in_steps {
                count += 1;
                *in_steps = true;
            }
        } else {
            *in_steps = false;
            count += 1;
        }
    }
    count
}

fn outline_finished_turns(events: Vec<Event>, starts_mid_turn: bool) -> Vec<Event> {
    if !events
        .iter()
        .any(|event| matches!(event.kind, EventKind::TurnFinished { .. }))
    {
        return events;
    }
    let mut out = Vec::with_capacity(events.len());
    let mut turn = Vec::new();
    let mut is_first_turn = starts_mid_turn;
    for event in events {
        let finished = matches!(event.kind, EventKind::TurnFinished { .. });
        turn.push(event);
        if finished {
            let should_outline = !is_first_turn
                && turn
                    .iter()
                    .any(|event| matches!(event.kind, EventKind::Step(_)))
                && !turn
                    .iter()
                    .any(|event| matches!(event.kind, EventKind::Skipped(_)));
            is_first_turn = false;
            if should_outline {
                out.extend(outline(std::mem::take(&mut turn)));
            } else {
                out.append(&mut turn);
            }
        }
    }
    out.append(&mut turn);
    out
}

fn earliest_required_index(events: &[Event], summary: &Summary) -> usize {
    let active_start = events
        .iter()
        .rposition(|event| matches!(event.kind, EventKind::TurnFinished { .. }))
        .map_or(0, |at| at + 1);
    let mut earliest = active_start;
    if let Some(qid) = summary.question
        && let Some(at) = events
            .iter()
            .position(|event| matches!(&event.kind, EventKind::Asked { id, .. } if *id == qid))
    {
        earliest = earliest.min(at);
    }
    if let Some(secret) = &summary.secret
        && let Some(at) = events.iter().position(
            |event| matches!(&event.kind, EventKind::SecretAsked(req) if req.id == secret.id),
        )
    {
        earliest = earliest.min(at);
    }
    for event in &events[active_start..] {
        if let EventKind::Delivered { messages, answers } = &event.kind {
            for mid in messages {
                if let Some(at) = events.iter().position(
                    |event| matches!(&event.kind, EventKind::UserMessage { id, .. } if id == mid),
                ) {
                    earliest = earliest.min(at);
                }
            }
            for qid in answers {
                if let Some(at) = events.iter().position(
                    |event| matches!(&event.kind, EventKind::Asked { id, .. } if id == qid),
                ) {
                    earliest = earliest.min(at);
                }
            }
        }
    }
    earliest
}

fn trim_leading_partial_turn(
    events: &mut Vec<Event>,
    hit_limit: bool,
    before_index: usize,
) -> bool {
    if !hit_limit || events.first().is_none_or(|event| event.seq <= 1) {
        return false;
    }
    let bound = before_index.min(events.len() / 2);
    if let Some(end) = events[..bound]
        .iter()
        .position(|event| matches!(event.kind, EventKind::TurnFinished { .. }))
    {
        events.drain(..=end);
        return true;
    }
    false
}

#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub summary: Summary,
    pub events: Vec<Event>,
    pub widgets: BTreeMap<u64, Widget>,
    pub widgets_through: u64,
    is_another_apps: bool,
}

impl From<TurnPage> for Copy {
    fn from(page: TurnPage) -> Self {
        let widgets_through = if page.widgets_complete {
            page.summary.seq
        } else {
            page.turns
                .first()
                .map_or(page.summary.seq, |turn| turn.first.saturating_sub(1))
        };
        Self {
            summary: page.summary,
            events: events_of(page.turns),
            widgets: page.widgets,
            widgets_through,
            is_another_apps: false,
        }
    }
}

fn newest(thread: ThreadId, limit: usize) -> ListTurns {
    ListTurns {
        thread,
        before: None,
        limit: Some(limit),
        widgets: true,
    }
}

struct Came {
    picture: Picture,
    is_original: bool,
}

async fn preview(link: &Link, which: Which) -> Result<Came, ClientError> {
    let Which { thread, blob, .. } = which;
    let asked = GetVersion {
        thread,
        blob,
        version: Version::Preview,
        from: 0,
        mark: String::new(),
    };
    let mut coming = link.passed(&asked).await?;
    let about = coming.about().clone();
    let mut bytes = vec![];
    while (bytes.len() as u64) < about.size {
        bytes.extend(coming.more().await?.ok_or(ClientError::Lost)?);
    }
    let mime = about.mime;
    Ok(Came {
        picture: Picture { mime, bytes },
        is_original: about.is_original,
    })
}

fn pictures_in(events: &[Event], thread: ThreadId) -> impl Iterator<Item = Which> {
    let blocks = events.iter().rev().flat_map(|event| event.kind.content());
    blocks.filter_map(move |block| {
        let (mime, Data::Blob { id, .. }, looks) = block.shown()? else {
            return None;
        };
        if !Kind::of_type(mime).has_preview() {
            return None;
        }
        Some(Which {
            thread,
            blob: *id,
            mark: looks.mark.as_deref().and_then(Mark::read),
            is_light: false,
        })
    })
}

fn events_of(turns: Vec<Turn>) -> Vec<Event> {
    turns.into_iter().flat_map(|turn| turn.events).collect()
}

impl Copy {
    pub fn starting(summary: Summary) -> Self {
        Self {
            summary,
            events: vec![],
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: false,
        }
    }

    pub fn start(event: Event) -> Result<Self, ApplyError> {
        let summary = Summary::start(&event)?;
        Ok(Self {
            events: vec![event],
            ..Self::starting(summary)
        })
    }

    pub fn seq(&self) -> u64 {
        self.events.last().map_or(0, Event::last_seq)
    }

    pub fn goes_on_from(&self) -> u64 {
        match self.is_another_apps {
            true => 0,
            false => self.seq(),
        }
    }

    pub fn before(&self) -> Option<u64> {
        let first = self.events.first().map(|event| event.seq);
        first.filter(|first| *first > 1)
    }

    pub fn add(&mut self, event: Event) -> Result<(), ApplyError> {
        if self.events.is_empty() {
            *self = Self::start(event)?;
            return Ok(());
        }
        self.summary.apply(&event)?;
        if event.seq > self.seq() {
            self.events.push(event);
        }
        Ok(())
    }

    pub fn put_older(&mut self, page: TurnPage) -> Vec<Event> {
        let complete = page.widgets_complete;
        let range = page_range(&page);
        let older = self.put_older_events(events_of(page.turns));
        if !older.is_empty() {
            if complete && let Some((first, last)) = range {
                self.widgets.retain(|&seq, _| seq < first || seq > last);
            }
            self.widgets.extend(page.widgets);
        }
        older
    }

    pub fn put_older_events(&mut self, older: Vec<Event>) -> Vec<Event> {
        let fits = older.last().map(|event| event.last_seq() + 1)
            == self.events.first().map(|event| event.seq);
        if !fits {
            return vec![];
        }
        self.events.splice(0..0, older.iter().cloned());
        older
    }

    pub fn put_turn(&mut self, turn: Turn) -> Vec<Event> {
        let newest = self.seq();
        let whole = turn.events.into_iter();
        let whole: Vec<_> = whole.filter(|event| event.last_seq() <= newest).collect();
        let (Some(first), Some(last)) = (whole.first(), whole.last()) else {
            return vec![];
        };
        if self
            .before()
            .is_some_and(|before| last.last_seq() + 1 < before)
        {
            return vec![];
        }
        let at = |seq| self.events.partition_point(|event| event.last_seq() < seq);
        let range = at(first.seq)..at(last.last_seq() + 1);
        self.events.splice(range, whole.iter().cloned());
        whole
    }
}

impl From<Copy> for Logged<Packed<Summary>, Packed<Event>> {
    fn from(copy: Copy) -> Self {
        Self {
            head: Packed(copy.summary),
            entries: packed(copy.events),
            is_from_this_app: !copy.is_another_apps,
        }
    }
}

impl From<Logged<Packed<Summary>, Packed<Event>>> for Copy {
    fn from(its: Logged<Packed<Summary>, Packed<Event>>) -> Self {
        let entries = its.entries.into_iter();
        Self {
            summary: its.head.0,
            events: entries.map(|Packed(event)| event).collect(),
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: !its.is_from_this_app,
        }
    }
}

fn packed(events: Vec<Event>) -> Vec<Packed<Event>> {
    events.into_iter().map(Packed).collect()
}

pub struct Saves {
    thread: ThreadId,
    log: LogOf<Conversations>,
    widgets: Items<Widgets>,
    copies: ThreadCache,
}

impl Saves {
    pub fn starts_over(&self, copy: &Copy) {
        if !copy.events.is_empty() {
            self.log
                .replace(self.thread, copy.seq(), copy.clone().into());
            self.merge_widgets(&copy.widgets, false, None, Some(copy.widgets_through));
        }
    }

    pub fn saved_widgets(&self) -> SavedWidgets {
        self.widgets
            .get(&self.thread)
            .map(|Packed(all)| all)
            .unwrap_or_default()
    }

    pub fn merge_widgets(
        &self,
        widgets: &BTreeMap<u64, Widget>,
        complete: bool,
        range: Option<(u64, u64)>,
        through: Option<u64>,
    ) {
        save_widgets(
            &self.widgets,
            self.thread,
            widgets,
            complete,
            range,
            through,
        );
    }

    pub fn adds(&self, copy: &Copy, events: Vec<Event>) {
        if !events.is_empty() {
            let head = Packed(copy.summary.clone());
            let events = packed(events);
            self.log.join(self.thread, copy.seq(), head, events);
        }
    }

    pub fn fills_what_lacks(&self, copy: &Copy) {
        if self.log.lacks(self.thread) {
            self.starts_over(copy);
        }
    }

    pub fn are_past(&self) -> bool {
        self.log.is_past()
    }

    pub fn closes(self, copy: Option<Copy>) {
        if let Some(copy) = copy.filter(|copy| !copy.events.is_empty()) {
            self.merge_widgets(&copy.widgets, false, None, Some(copy.widgets_through));
            self.log.replace(self.thread, copy.seq(), copy.into());
        }
    }
}

impl Drop for Saves {
    fn drop(&mut self) {
        let open = &mut self.copies.lock().open;
        if let Some(at) = open.iter().position(|open| *open == self.thread) {
            open.remove(at);
        }
    }
}

pub struct Stores {
    previews: Items<Previews>,
    pictures: Items<Pictures>,
}

impl Stores {
    fn of(local: &LocalStore) -> Self {
        Self {
            previews: local.items(),
            pictures: local.items(),
        }
    }

    fn whole(&self, which: Which) -> Option<Picture> {
        let light = || self.pictures.get(&which.key());
        let original = self.original(which.original());
        original.or_else(|| which.is_light.then(light).flatten())
    }

    fn original(&self, which: Which) -> Option<Picture> {
        let key = which.key();
        let from_before_marks = |mark: Mark| {
            let unmarked = Which {
                mark: None,
                ..which
            };
            let kept = self.pictures.get(&unmarked.key())?;
            mark.is_of(&kept.bytes).then_some(kept)
        };
        let is_whole = |mark: Mark| {
            let preview = self.previews.get(&key)?;
            mark.is_of(&preview.bytes).then_some(preview)
        };
        self.pictures
            .get(&key)
            .or_else(|| which.mark.and_then(is_whole))
            .or_else(|| which.mark.and_then(from_before_marks))
    }

    fn keeps(&self, which: Which, came: &Came) {
        let key = which.key();
        self.previews.put(&key, came.picture.clone());
        let is_it = |mark: Mark| mark.is_of(&came.picture.bytes);
        if came.is_original && which.mark.is_none_or(is_it) {
            self.pictures.put(&key, came.picture.clone());
        }
    }
}

struct Kept {
    local: LocalStore,
    downloads: Downloads,
    early: usize,
    round: u64,
    open: Vec<ThreadId>,
    asked: HashMap<ThreadId, u64>,
    next: VecDeque<ThreadId>,
    asking: usize,
    brings_previews: bool,
    likeliest: Vec<ThreadId>,
    pictures: VecDeque<Which>,
}

#[derive(Clone)]
pub struct ThreadCache {
    kept: Arc<Mutex<Kept>>,
    asks_previews: Arc<Semaphore>,
    asks_ahead: Arc<Semaphore>,
}

impl ThreadCache {
    pub fn on(local: &LocalStore) -> Self {
        let copies = Self::ahead(local, EARLY);
        copies.lock().brings_previews = true;
        copies
    }

    pub fn ahead(local: &LocalStore, early: usize) -> Self {
        Self {
            kept: Arc::new(Mutex::new(Kept::on(local, early))),
            asks_previews: Arc::new(Semaphore::new(PREVIEWS_AT_ONCE)),
            asks_ahead: Arc::new(Semaphore::new(1)),
        }
    }

    pub fn moves_to(&self, local: &LocalStore) {
        let mut kept = self.lock();
        kept.local = local.clone();
        kept.leaves();
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub fn is_cleared(&self) {
        self.local().clear();
    }

    fn local(&self) -> LocalStore {
        self.lock().local.clone()
    }

    pub fn open(&self, thread: ThreadId) -> (Option<Copy>, Saves) {
        let log = self.local().log::<Conversations>();
        self.lock().open.push(thread);
        let copy = log.read_tail(thread, INITIAL_EVENTS).map(|logged| {
            let mut hit_limit = logged.entries.len() == INITIAL_EVENTS;
            let mut raw_read = logged.entries.len();
            let mut copy = Copy::from(logged);
            let mut needs = OpenNeeds::new(&copy.summary);
            let mut chunks = if copy.events.is_empty() {
                vec![]
            } else {
                needs.observe(&copy.events);
                vec![std::mem::take(&mut copy.events)]
            };
            loop {
                let first = chunks
                    .last()
                    .and_then(|chunk| chunk.first())
                    .map_or(1, |event| event.seq);
                if first <= 1 {
                    hit_limit = false;
                    break;
                }
                let need_state = needs.missing_state();
                let need_more_outlined = hit_limit
                    && raw_read < MAX_RAW_READ_ON_OPEN
                    && needs.estimated_outlined < INITIAL_EVENTS;
                if !need_state && !need_more_outlined {
                    break;
                }
                let Some(entries) = log.read_before(thread, first, LOCAL_OLDER_EVENTS) else {
                    break;
                };
                if entries.is_empty() {
                    hit_limit = false;
                    break;
                }
                hit_limit = entries.len() == LOCAL_OLDER_EVENTS;
                raw_read += entries.len();
                let chunk: Vec<Event> = entries.into_iter().map(|Packed(event)| event).collect();
                if !chunk
                    .last()
                    .is_some_and(|event| event.last_seq() + 1 == first)
                {
                    hit_limit = false;
                    break;
                }
                needs.observe(&chunk);
                chunks.push(chunk);
            }
            let mut events = flatten_chunks(chunks);
            let earliest = earliest_required_index(&events, &copy.summary);
            let trimmed = trim_leading_partial_turn(&mut events, hit_limit, earliest);
            let starts_mid_turn =
                hit_limit && !trimmed && events.first().is_some_and(|event| event.seq > 1);
            copy.events = outline_finished_turns(events, starts_mid_turn);
            if let Some(Packed(saved)) = self.local().items::<Widgets>().get(&thread) {
                copy.widgets = saved.by_seq;
                copy.widgets_through = saved.through;
            }
            copy
        });
        let saves = Saves {
            thread,
            log,
            widgets: self.local().items(),
            copies: self.clone(),
        };
        (copy, saves)
    }

    pub fn saves(&self, thread: ThreadId) -> Saves {
        let log = self.local().log();
        self.lock().open.push(thread);
        Saves {
            thread,
            log,
            widgets: self.local().items(),
            copies: self.clone(),
        }
    }

    pub fn event_at(&self, thread: ThreadId, seq: u64) -> Option<Event> {
        let Packed(event) = self.local().log::<Conversations>().read_at(thread, seq)?;
        (event.seq == seq).then_some(event)
    }

    pub fn turn_at(&self, thread: ThreadId, seq: u64) -> Option<Turn> {
        let log = self.local().log::<Conversations>();
        let Packed(pivot) = log.read_at(thread, seq)?;
        if matches!(pivot.kind, EventKind::Skipped(_)) {
            return None;
        }
        let mut before_chunks: Vec<Vec<Event>> = Vec::new();
        let mut cursor = pivot.seq;
        while cursor > 1 {
            let entries = log.read_before(thread, cursor, LOCAL_OLDER_EVENTS)?;
            if entries.is_empty() {
                break;
            }
            let chunk: Vec<Event> = entries.into_iter().map(|Packed(event)| event).collect();
            if !chunk
                .last()
                .is_some_and(|event| event.last_seq() + 1 == cursor)
            {
                return None;
            }
            if let Some(end) = chunk
                .iter()
                .rposition(|event| matches!(event.kind, EventKind::TurnFinished { .. }))
            {
                let tail = chunk[end + 1..].to_vec();
                if !tail.is_empty() {
                    before_chunks.push(tail);
                }
                break;
            }
            cursor = chunk[0].seq;
            before_chunks.push(chunk);
        }
        let mut events = flatten_chunks(before_chunks);
        let pivot_finished = matches!(pivot.kind, EventKind::TurnFinished { .. });
        let mut after_cursor = pivot.last_seq();
        events.push(pivot);
        if !pivot_finished {
            loop {
                let entries = log.read_after(thread, after_cursor, LOCAL_OLDER_EVENTS)?;
                if entries.is_empty() {
                    break;
                }
                let chunk: Vec<Event> = entries.into_iter().map(|Packed(event)| event).collect();
                if !chunk
                    .first()
                    .is_some_and(|event| event.seq == after_cursor + 1)
                {
                    return None;
                }
                if let Some(end) = chunk
                    .iter()
                    .position(|event| matches!(event.kind, EventKind::TurnFinished { .. }))
                {
                    events.extend(chunk.into_iter().take(end + 1));
                    break;
                }
                after_cursor = chunk.last().unwrap().last_seq();
                events.extend(chunk);
            }
        }
        if events.is_empty()
            || !matches!(
                events.last().map(|event| &event.kind),
                Some(EventKind::TurnFinished { .. })
            )
            || events
                .iter()
                .any(|event| matches!(event.kind, EventKind::Skipped(_)))
            || !events
                .windows(2)
                .all(|two| two[0].last_seq() + 1 == two[1].seq)
        {
            return None;
        }
        let first = events[0].seq;
        let last = events.last().unwrap().last_seq();
        Some(Turn {
            first,
            last,
            events,
            checked_out: None,
        })
    }

    pub fn older(&self, thread: ThreadId, before: u64, until: Option<u64>) -> Option<Vec<Event>> {
        let log = self.local().log::<Conversations>();
        let mut chunks: Vec<Vec<Event>> = Vec::new();
        let mut cursor = before;
        let mut raw_read = 0usize;
        let mut estimated_outlined = 0usize;
        let mut in_steps = false;
        let mut hit_limit;
        loop {
            let entries = log.read_before(thread, cursor, LOCAL_OLDER_EVENTS)?;
            if entries.is_empty() {
                hit_limit = false;
                break;
            }
            hit_limit = entries.len() == LOCAL_OLDER_EVENTS;
            raw_read += entries.len();
            let chunk: Vec<Event> = entries.into_iter().map(|Packed(event)| event).collect();
            if !chunk
                .last()
                .is_some_and(|event| event.last_seq() + 1 == cursor)
            {
                hit_limit = false;
                break;
            }
            cursor = chunk[0].seq;
            if until.is_none() {
                estimated_outlined += count_chunk_outlined(&chunk, &mut in_steps);
            }
            chunks.push(chunk);
            if cursor <= 1 {
                hit_limit = false;
                break;
            }
            if let Some(target) = until {
                if cursor <= target {
                    break;
                }
            } else if raw_read >= MAX_RAW_READ_PER_OLDER || estimated_outlined >= LOCAL_OLDER_EVENTS
            {
                break;
            }
        }
        let mut events = flatten_chunks(chunks);
        let target_index = until
            .and_then(|target| events.iter().position(|event| event.last_seq() >= target))
            .unwrap_or(events.len());
        let trimmed = trim_leading_partial_turn(&mut events, hit_limit, target_index);
        let starts_mid_turn =
            hit_limit && !trimmed && events.first().is_some_and(|event| event.seq > 1);
        let events = outline_finished_turns(events, starts_mid_turn);
        (!events.is_empty()).then_some(events)
    }

    pub fn hold(&self, link: &Link, which: Which) -> Holds {
        let kept = self.lock();
        let folder = kept.local.folder_for_parts();
        kept.downloads
            .hold(link, which, Stores::of(&kept.local), folder)
    }

    pub fn holds_again(&self, link: &Link, which: Which) -> Holds {
        self.lock().downloads.again(&which.key());
        self.hold(link, which)
    }

    pub fn whole(&self, link: &Link, which: Which) -> Asked<Picture> {
        link.run(self.hold(link, which).whole())
    }

    fn is_here(&self, which: Which) -> Option<Picture> {
        let (stores, downloads) = {
            let kept = self.lock();
            (Stores::of(&kept.local), kept.downloads.clone())
        };
        let key = which.key();
        let here = || downloads.here(&key).map(|its| (*its).clone());
        let original = || here().or_else(|| stores.pictures.get(&key));
        let looks_the_same = |its: &Picture| Kind::of_type(&its.mime) == Kind::Picture;
        stores
            .previews
            .get(&key)
            .or_else(|| original().filter(looks_the_same))
    }

    pub fn preview(&self, link: &Link, which: Which) -> Asked<Picture> {
        let (copies, asks) = (self.clone(), link.clone());
        let stores = Stores::of(&self.local());
        link.run(async move {
            if let Some(here) = copies.is_here(which) {
                return Ok(here);
            }
            copies.brings_preview(&asks, which, &stores).await
        })
    }

    async fn brings_preview(
        &self,
        link: &Link,
        which: Which,
        stores: &Stores,
    ) -> Result<Picture, ClientError> {
        let _turn = self.asks_previews.acquire().await;
        let came = preview(link, which).await.map_err(|why| match why {
            ClientError::Refused {
                code: ErrorCode::Gone,
                message,
            } if stores.whole(which.light()).is_some() => ClientError::Refused {
                code: ErrorCode::NoPreview,
                message,
            },
            why => why,
        })?;
        stores.keeps(which, &came);
        Ok(came.picture)
    }

    pub fn has_sent(&self, thread: ThreadId, mark: Mark, picture: Picture) {
        let key = (thread, mark.to_string());
        self.local().items::<Pictures>().put(&key, picture);
    }

    pub fn pictures_here(&self, thread: ThreadId) -> BTreeSet<String> {
        let local = self.local();
        let previews = local.items::<Previews>().names(thread);
        previews
            .into_iter()
            .chain(local.items::<Pictures>().names(thread))
            .collect()
    }

    pub fn cached_icon(&self, sum: &String) -> Option<Vec<u8>> {
        self.local()
            .items::<Icons>()
            .get(sum)
            .filter(|icon| sum_of(icon) == *sum)
    }

    pub fn icon(&self, link: &Link, sum: String) -> Asked<Vec<u8>> {
        let (icons, asks) = (self.local().items::<Icons>(), link.clone());
        link.run(async move {
            if let Some(kept) = icons.get(&sum).filter(|icon| sum_of(icon) == sum) {
                return Ok(kept);
            }
            let icon = asks.icon(sum.clone()).await?;
            icons.put(&sum, icon.clone());
            Ok(icon)
        })
    }

    pub fn forget(&self) {
        self.lock().leaves();
    }

    pub fn is_back(&self) {
        self.lock().asked.clear();
    }

    pub fn keep_up(&self, link: &Link, index: &Index) {
        let (more, round) = {
            let mut kept = self.lock();
            kept.drop_deleted(index);
            kept.next = kept.wanted(index).into();
            let more = AT_ONCE.min(kept.next.len()).saturating_sub(kept.asking);
            kept.asking += more;
            (more, kept.round)
        };
        for _ in 0..more {
            let (copies, asks) = (self.clone(), link.clone());
            link.spawn(async move {
                while let Some((thread, log, widgets)) = copies.next(round) {
                    copies.bring(&asks, thread, log, widgets).await;
                }
                let _turn = copies.asks_ahead.acquire().await;
                while let Some((which, stores)) = copies.next_picture(round) {
                    if copies.is_here(which).is_none() {
                        let _ = copies.brings_preview(&asks, which, &stores).await;
                    }
                }
            });
        }
    }

    async fn bring(
        &self,
        link: &Link,
        thread: ThreadId,
        log: LogOf<Conversations>,
        widgets: Items<Widgets>,
    ) {
        if let Some((held_first, held_cursor, true)) = log.head_span(thread) {
            let Ok(newest) = link.ask(newest(thread, NEWEST_TURNS)).await else {
                return;
            };
            let complete = newest.widgets_complete;
            let range = page_range(&newest);
            let copy = Copy::from(newest);
            if let Some(first) = copy.events.first().map(|event| event.seq)
                && ((first <= held_cursor + 1 && held_first <= first) || copy.before().is_none())
            {
                return self.came(thread, &log, &widgets, copy, complete, range);
            }
        }
        if let Ok(page) = link.ask(newest(thread, TURNS_AT_FIRST)).await {
            let complete = page.widgets_complete;
            let range = page_range(&page);
            self.came(thread, &log, &widgets, page.into(), complete, range);
        }
    }

    fn next(&self, round: u64) -> Option<(ThreadId, LogOf<Conversations>, Items<Widgets>)> {
        let mut kept = self.lock();
        if kept.round != round {
            return None;
        }
        let next = kept.next.pop_front();
        if next.is_none() {
            kept.asking -= 1;
        }
        next.map(|thread| (thread, kept.local.log(), kept.local.items()))
    }

    fn next_picture(&self, round: u64) -> Option<(Which, Stores)> {
        let mut kept = self.lock();
        let is_last = kept.round == round && kept.asking == 0;
        let next = is_last.then(|| kept.pictures.pop_front()).flatten()?;
        Some((next, Stores::of(&kept.local)))
    }

    fn came(
        &self,
        thread: ThreadId,
        log: &LogOf<Conversations>,
        widgets: &Items<Widgets>,
        copy: Copy,
        complete: bool,
        range: Option<(u64, u64)>,
    ) {
        if !copy.events.is_empty() {
            let through = complete.then_some(copy.seq());
            save_widgets(widgets, thread, &copy.widgets, complete, range, through);
            self.lock().wants_previews(thread, &copy.events);
            log.replace(thread, copy.seq(), copy.into());
        }
    }
}

pub(crate) fn page_range(page: &TurnPage) -> Option<(u64, u64)> {
    page.turns
        .first()
        .zip(page.turns.last())
        .map(|(first, last)| (first.first, last.last))
}

fn save_widgets(
    store: &Items<Widgets>,
    thread: ThreadId,
    incoming: &BTreeMap<u64, Widget>,
    complete: bool,
    range: Option<(u64, u64)>,
    through: Option<u64>,
) {
    if !complete && incoming.is_empty() && through.is_none() {
        return;
    }
    let incoming = incoming.clone();
    store.update(&thread, move |current| {
        let mut saved = current.map(|Packed(it)| it).unwrap_or_default();
        let had = !saved.by_seq.is_empty() || saved.through > 0;
        if complete && let Some((first, last)) = range {
            saved.by_seq.retain(|&seq, _| seq < first || seq > last);
        }
        saved.by_seq.extend(incoming);
        if let Some(through) = through {
            saved.through = saved.through.max(through);
        }
        (had || !saved.by_seq.is_empty() || saved.through > 0).then_some(Packed(saved))
    });
}

impl Default for ThreadCache {
    fn default() -> Self {
        Self::on(&LocalStore::memory())
    }
}

impl Kept {
    fn on(local: &LocalStore, early: usize) -> Self {
        Self {
            local: local.clone(),
            downloads: Downloads::default(),
            early,
            round: 0,
            open: vec![],
            asked: HashMap::new(),
            next: VecDeque::new(),
            asking: 0,
            brings_previews: false,
            likeliest: vec![],
            pictures: VecDeque::new(),
        }
    }

    fn leaves(&mut self) {
        self.downloads = Downloads::default();
        self.round += 1;
        self.asking = 0;
        self.asked.clear();
        self.next.clear();
        self.likeliest.clear();
        self.pictures.clear();
    }

    fn wants_previews(&mut self, thread: ThreadId, events: &[Event]) {
        if self.brings_previews && self.likeliest.contains(&thread) {
            self.pictures.retain(|which| which.thread != thread);
            let newest = pictures_in(events, thread).take(PREVIEWS_OF_EACH);
            self.pictures.extend(newest);
        }
    }

    fn drop_deleted(&mut self, index: &Index) {
        self.asked
            .retain(|thread, _| index.threads.contains_key(thread));
    }

    fn wanted(&mut self, index: &Index) -> Vec<ThreadId> {
        let is_online = |listed: &Listed| index.device(listed.worker).is_online();
        let likely = |listed: &Listed| {
            let summary = &listed.summary;
            let first = summary.pinned || listed.status.needs.is_some();
            (first, summary.last_active_ms)
        };
        let threads = index.threads.iter();
        let mut threads: Vec<_> = threads
            .filter(|(_, listed)| listed.summary.archived.is_none() && is_online(listed))
            .collect();
        threads.sort_by_key(|(_, listed)| std::cmp::Reverse(likely(listed)));
        threads.truncate(self.early);
        let likeliest = threads.iter().take(THREADS_WITH_PREVIEWS);
        self.likeliest = likeliest.map(|(thread, _)| **thread).collect();
        let cursors = self.local.log::<Conversations>().cursors();
        threads.retain(|(thread, listed)| {
            self.is_behind(**thread, cursors.get(thread).copied(), listed)
        });
        for (thread, listed) in &threads {
            self.asked.insert(**thread, listed.summary.seq);
        }
        threads.into_iter().map(|(thread, _)| *thread).collect()
    }

    fn is_behind(&self, thread: ThreadId, cursor: Option<u64>, now: &Listed) -> bool {
        let is_waiting = self.next.contains(&thread);
        let was_asked = self
            .asked
            .get(&thread)
            .is_some_and(|seq| *seq >= now.summary.seq);
        if self.open.contains(&thread) || (was_asked && !is_waiting) {
            return false;
        }
        cursor.is_none_or(|seq| seq < now.summary.seq && !now.status.works())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::summary;
    use meh_link::api::WorkerInfo;
    use meh_proto::{
        compact_events::Skipped,
        event::EventKind,
        id::{DeviceId, ProjectId},
    };
    use meh_testing::PatchSummary as _;

    fn note(seq: u64) -> Event {
        let text = seq.to_string();
        Event {
            seq,
            at_ms: seq,
            kind: EventKind::note(text),
        }
    }

    fn skipped(seq: u64, last: u64) -> Event {
        let skipped = Skipped {
            last,
            ..Skipped::default()
        };
        Event {
            kind: EventKind::Skipped(skipped),
            ..note(seq)
        }
    }

    fn turn(events: Vec<Event>) -> Turn {
        Turn {
            first: events[0].seq,
            last: events[events.len() - 1].last_seq(),
            events,
            checked_out: None,
        }
    }

    fn page(seq: u64, before: Option<u64>, turns: Vec<Vec<Event>>) -> TurnPage {
        let mut summary = summary("Fix the login page");
        summary.seq = seq;
        TurnPage {
            summary,
            turns: turns.into_iter().map(turn).collect(),
            before,
            widgets: BTreeMap::new(),
            widgets_complete: false,
        }
    }

    fn seqs(copy: &Copy) -> Vec<u64> {
        copy.events.iter().map(|event| event.seq).collect()
    }

    #[test]
    fn a_copy_grows_at_both_ends_and_in_the_middle() {
        let newest = vec![vec![note(5), skipped(6, 8), note(9)], vec![note(10)]];
        let mut copy = Copy::from(page(10, Some(5), newest));
        assert_eq!((copy.seq(), copy.before()), (10, Some(5)));
        copy.add(note(11)).unwrap();
        copy.add(note(11)).unwrap();
        assert!(copy.add(note(13)).is_err());

        assert!(copy.put_turn(turn(vec![note(2), note(3)])).is_empty());
        assert_eq!(copy.before(), Some(5));
        assert_eq!(copy.put_older(page(10, Some(2), vec![vec![note(2)]])), []);
        let older = page(10, None, vec![vec![note(1), skipped(2, 4)]]);
        assert_eq!(copy.put_older(older).len(), 2);
        assert_eq!(copy.before(), None);

        let whole = copy.put_turn(turn((5..10).map(note).collect()));
        assert_eq!(whole.len(), 5);
        assert_eq!(seqs(&copy), [1, 2, 5, 6, 7, 8, 9, 10, 11]);
        let went_on = copy.put_turn(turn((10..15).map(note).collect()));
        assert_eq!(went_on.len(), 2, "what's new comes by itself, in order");
        assert_eq!(seqs(&copy), [1, 2, 5, 6, 7, 8, 9, 10, 11]);
    }

    fn threads(all: &[(u64, u64, bool)]) -> Index {
        let worker = DeviceId::made_at(1);
        let mut index = Index::default();
        let info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        index.workers.insert(worker, info);
        for &(id, seq, running) in all {
            let mut summary = summary("Fix the login page");
            (summary.seq, summary.last_active_ms) = (seq, id);
            summary.patch("running", running);
            let listed = Listed::new(worker, ProjectId::made_at(1), summary);
            index.threads.insert(thread(id), listed);
        }
        index
    }

    fn thread(id: u64) -> ThreadId {
        format!("{id:026}").parse().unwrap()
    }

    fn kept(early: usize) -> Kept {
        Kept::on(&LocalStore::memory(), early)
    }

    #[test]
    fn a_pinned_thread_comes_first_and_an_archived_or_unreachable_one_never() {
        let mut kept = kept(5);
        let mut index = threads(&[(1, 5, false), (2, 5, false), (3, 5, false)]);
        let mut change = |id, change: fn(&mut Listed)| {
            change(index.threads.get_mut(&thread(id)).unwrap());
        };
        change(1, |listed| listed.summary.pinned = true);
        change(3, |listed| listed.worker = DeviceId::made_at(9));
        assert_eq!(kept.wanted(&index), [thread(1), thread(2)]);
    }

    #[tokio::test]
    async fn bringing_newest_turns_joins_cache_beyond_initial_window_in_one_request() {
        let copies = ThreadCache::default();
        let events: Vec<Event> = (1..=400).map(note).collect();
        let mut head = summary("Long thread");
        head.seq = 400;
        copies.saves(thread(1)).closes(Some(Copy {
            summary: head,
            events,
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: false,
        }));

        let says = Arc::new(crate::link::stub_gateway::Says::default());
        let newest_page = page(420, Some(101), vec![(101..=420).map(note).collect()]);
        says.will_say(Ok(serde_json::to_value(newest_page).unwrap()));
        let log = copies.local().log::<Conversations>();
        let widgets = copies.local().items::<Widgets>();
        copies.bring(&says.link(), thread(1), log, widgets).await;

        assert_eq!(says.asked().len(), 1);
        let full = copies
            .local()
            .log::<Conversations>()
            .read(thread(1))
            .expect("saved");
        assert_eq!(full.entries.len(), 420);
        assert_eq!(full.entries.first().unwrap().0.seq, 1);
        assert_eq!(full.entries.last().unwrap().0.seq, 420);

        let stale_page = page(410, Some(350), vec![vec![skipped(350, 410)]]);
        says.will_say(Ok(serde_json::to_value(stale_page).unwrap()));
        let log = copies.local().log::<Conversations>();
        let widgets = copies.local().items::<Widgets>();
        copies.bring(&says.link(), thread(1), log, widgets).await;
        let still_raw = copies
            .local()
            .log::<Conversations>()
            .read(thread(1))
            .expect("saved");
        assert_eq!(still_raw.entries.len(), 420);
        assert_eq!(still_raw.entries.last().unwrap().0.seq, 420);
    }

    #[test]
    fn likely_threads_are_wanted_once_and_again_when_they_come_to_rest() {
        let mut kept = kept(2);
        let index = threads(&[(1, 5, false), (2, 5, false), (3, 5, true)]);
        assert_eq!(kept.wanted(&index), [thread(3), thread(2)]);
        assert_eq!(kept.wanted(&index), [], "asked already");
        let log = kept.local.log::<Conversations>();
        for id in [2, 3] {
            log.replace(thread(id), 5, talk(1..=5).into());
        }
        let went_on = threads(&[(2, 9, false), (3, 9, true)]);
        assert_eq!(kept.wanted(&went_on), [thread(2)], "not while it works");
        kept.open = vec![thread(3)];
        let at_rest = threads(&[(2, 9, false), (3, 12, false)]);
        assert_eq!(kept.wanted(&at_rest), [], "the open one follows by itself");
        kept.drop_deleted(&threads(&[(2, 9, false)]));
        assert!(kept.asked.keys().eq([&thread(2)]));
    }

    fn talk(seqs: std::ops::RangeInclusive<u64>) -> Copy {
        let last = *seqs.end();
        page(last, None, vec![seqs.map(note).collect()]).into()
    }

    #[test]
    fn a_copy_that_came_late_doesnt_replace_a_newer_one() {
        let copies = ThreadCache::default();
        let came = |seq| {
            let log = copies.local().log();
            let widgets = copies.local().items();
            copies.came(thread(1), &log, &widgets, talk(1..=seq), false, None);
        };
        let now = || {
            let (copy, saves) = copies.open(thread(1));
            saves.closes(None);
            copy.map(|copy| copy.seq())
        };
        came(9);
        came(5);
        assert_eq!(now(), Some(9));
        let (copy, saves) = copies.open(thread(1));
        came(12);
        saves.closes(copy);
        assert_eq!(now(), Some(12));
    }

    #[test]
    fn what_the_janitor_let_go_is_fetched_again_once_the_gateway_is_back() {
        let copies = ThreadCache::default();
        copies.open(thread(1)).1.closes(Some(talk(1..=5)));
        let index = threads(&[(1, 5, false)]);
        assert_eq!(copies.lock().wanted(&index), []);
        copies.local().threads_are(BTreeSet::new());
        copies.is_back();
        assert_eq!(copies.lock().wanted(&index), [thread(1)]);
    }

    #[test]
    fn a_window_that_closed_isnt_open_anymore_however_it_closed() {
        let copies = ThreadCache::default();
        let index = threads(&[(1, 5, false)]);
        let two = [copies.open(thread(1)).1, copies.open(thread(1)).1];
        for saves in two {
            assert_eq!(copies.lock().wanted(&index), []);
            drop(saves);
        }
        assert_eq!(copies.lock().wanted(&index), [thread(1)]);
    }

    #[test]
    fn whoever_asks_a_gateway_never_gets_the_next_ones_threads() {
        let copies = ThreadCache::default();
        let begins = || {
            let mut kept = copies.lock();
            kept.asking += 1;
            kept.next = [thread(1), thread(2)].into();
            kept.round
        };
        let before = begins();
        assert!(copies.next(before).is_some());
        for leaves in [ThreadCache::forget, |its: &ThreadCache| {
            its.moves_to(&LocalStore::memory());
        }] {
            let before = begins();
            leaves(&copies);
            let now = begins();
            assert!(copies.next(before).is_none());
            assert_eq!(copies.lock().asking, 1, "it doesn't count anymore");
            assert!(copies.next(now).is_some());
        }
    }

    fn small(mark: Option<Mark>) -> (Which, Came) {
        let which = Which {
            thread: thread(1),
            blob: meh_proto::id::BlobId::made_at(1),
            mark,
            is_light: false,
        };
        let came = Came {
            picture: Picture {
                mime: "image/png".into(),
                bytes: b"small".into(),
            },
            is_original: true,
        };
        (which, came)
    }

    #[test]
    fn a_small_picture_that_came_as_its_preview_isnt_fetched_again_when_its_opened() {
        for (mark, is_here) in [
            (None, true),
            (Mark::read(&sum_of(b"small")), true),
            (Mark::read(&sum_of(b"a large one")), false),
        ] {
            let stores = Stores::of(&LocalStore::memory());
            let (which, came) = small(mark);
            stores.keeps(which, &came);
            assert_eq!(stores.original(which), is_here.then_some(came.picture));
        }
    }

    #[test]
    fn a_picture_kept_before_pictures_had_marks_is_found_by_its_mark() {
        let stores = Stores::of(&LocalStore::memory());
        let (unmarked, came) = small(None);
        stores.pictures.put(&unmarked.key(), came.picture.clone());
        let marked = Which {
            mark: Mark::read(&sum_of(b"small")),
            ..unmarked
        };
        assert_eq!(stores.original(marked), Some(came.picture));
        let another = Which {
            mark: Mark::read(&sum_of(b"a large one")),
            ..unmarked
        };
        assert_eq!(stores.original(another), None);
    }

    #[test]
    fn a_picture_that_comes_after_its_gateway_was_left_isnt_kept() {
        let copies = ThreadCache::default();
        let stores = Stores::of(&copies.local());
        let before = copies.lock().downloads.clone();
        copies.local().clear();
        copies.forget();
        let (which, came) = small(None);
        stores.keeps(which, &came);
        assert_eq!(copies.is_here(which), None);
        assert!(!copies.lock().downloads.is_same(&before));
    }

    #[test]
    fn a_turn_thats_running_is_there_after_a_crash() {
        let folder = meh_testing::TestDir::new();
        let local = LocalStore::open(&folder);
        let (none, saves) = ThreadCache::on(&local).open(thread(1));
        assert_eq!(none, None);
        let mut copy = talk(3..=5);
        saves.starts_over(&copy);
        copy.add(note(6)).unwrap();
        saves.adds(&copy, vec![note(6)]);
        let older = copy.put_older(page(6, None, vec![vec![note(1), note(2)]]));
        saves.adds(&copy, older);
        local.waits();

        let again = ThreadCache::on(&LocalStore::open(&folder));
        let cursors = again.local().log::<Conversations>().cursors();
        assert_eq!(cursors, [(thread(1), 6)].into());
        assert_eq!(again.open(thread(1)).0, Some(copy));
    }

    #[test]
    fn what_another_version_kept_is_shown_but_fetched_from_the_start() {
        let copies = ThreadCache::default();
        let mut copy = talk(1..=9);
        copy.is_another_apps = true;
        copies.open(thread(1)).1.closes(Some(copy));
        let index = threads(&[(1, 9, false)]);
        let (copy, saves) = copies.open(thread(1));
        let mut copy = copy.unwrap();
        assert_eq!((copy.seq(), copy.goes_on_from()), (9, 0));
        copy.add(note(10)).unwrap();
        saves.adds(&copy, vec![note(10)]);
        saves.closes(Some(copy));
        assert_eq!(copies.lock().wanted(&index), [thread(1)]);
        assert_eq!(copies.open(thread(1)).0.unwrap().goes_on_from(), 0);
    }

    #[test]
    fn a_thread_that_was_open_when_the_gateway_was_left_isnt_kept_again() {
        let copies = ThreadCache::default();
        copies.open(thread(1)).1.closes(Some(talk(1..=3)));
        let (copy, saves) = copies.open(thread(1));
        copies.local().clear();
        copies.forget();
        saves.closes(copy);
        assert_eq!(copies.open(thread(1)).0, None);
    }

    #[test]
    fn what_couldnt_be_added_is_saved_whole_once_it_rests() {
        let copies = ThreadCache::default();
        let (_, saves) = copies.open(thread(1));
        let mut copy = talk(1..=3);
        saves.starts_over(&copy);
        copies.local().threads_are(BTreeSet::new());
        copy.add(note(4)).unwrap();
        saves.adds(&copy, vec![note(4)]);
        assert_eq!(copies.open(thread(1)).0, None);
        saves.fills_what_lacks(&copy);
        assert_eq!(copies.open(thread(1)).0, Some(copy));
    }

    #[test]
    fn opening_a_large_cached_thread_reads_only_the_newest_tail_and_pages_older_locally() {
        use meh_proto::event::{TurnEnd, Usage};

        let copies = ThreadCache::default();
        let mut events = vec![];
        let mut seq = 1u64;
        for _ in 0..100 {
            for offset in 0..9 {
                events.push(note(seq + offset));
            }
            events.push(Event {
                seq: seq + 9,
                at_ms: seq + 9,
                kind: EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
            });
            seq += 10;
        }
        let mut summary = summary("The Holdouts");
        summary.seq = 1000;
        let full = Copy {
            summary,
            events: events.clone(),
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: false,
        };
        copies.saves(thread(1)).closes(Some(full));

        let (tail, saves) = copies.open(thread(1));
        let mut copy = tail.expect("cached tail");
        assert!(copy.events.len() <= INITIAL_EVENTS);
        assert_eq!(copy.seq(), 1000);
        let first = copy.before().expect("older entries remain on disk");
        assert_eq!(first % 10, 1, "starts on a turn boundary, got {first}");

        copy.add(note(1001)).unwrap();
        saves.adds(&copy, vec![note(1001)]);
        saves.closes(Some(copy.clone()));

        let (reopened, _) = copies.open(thread(1));
        let mut paged = reopened.unwrap();
        assert_eq!(paged.seq(), 1001);
        while let Some(before) = paged.before() {
            let chunk = copies
                .older(thread(1), before, None)
                .expect("older chunk from local store");
            assert!(chunk.len() <= LOCAL_OLDER_EVENTS);
            assert!(!paged.put_older_events(chunk).is_empty());
        }
        assert_eq!(paged.events.len(), 1001);
        assert_eq!(paged.events.first().unwrap().seq, 1);
        assert_eq!(paged.events.last().unwrap().seq, 1001);
        assert_eq!(copies.event_at(thread(1), 42).map(|e| e.seq), Some(42));
    }

    #[test]
    fn opening_a_cached_thread_preserves_long_active_turn_question_secret_and_delivered_message() {
        use meh_proto::{
            content::Block,
            event::{SecretRequest, TurnEnd, Usage},
            id::{QuestionId, SecretRequestId},
        };

        let finish = |seq| Event {
            seq,
            at_ms: seq,
            kind: EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
        };

        let copies = ThreadCache::default();
        let mut events: Vec<Event> = (1..=100).map(note).collect();
        events.push(finish(101));
        events.push(Event {
            seq: 102,
            at_ms: 102,
            kind: EventKind::TurnStarted,
        });
        events.extend((103..=450).map(note));
        let mut head = summary("Long active turn");
        head.seq = 450;
        copies.saves(thread(1)).closes(Some(Copy {
            summary: head,
            events,
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: false,
        }));
        let (opened, _) = copies.open(thread(1));
        let opened = opened.unwrap();
        assert!(
            opened
                .events
                .iter()
                .any(|event| event.seq == 102 && matches!(event.kind, EventKind::TurnStarted)),
            "active turn start must stay in initial window, first seq was {}",
            opened.events[0].seq
        );

        let qid = QuestionId::made_at(7);
        let mut events = vec![];
        for seq in 1..=500 {
            if seq == 150 {
                events.push(Event {
                    seq,
                    at_ms: seq,
                    kind: EventKind::Asked {
                        id: qid,
                        question: "Proceed?".into(),
                        choices: vec!["Yes".into()],
                        pick: None,
                        blocks: false,
                        offer: None,
                    },
                });
            } else if seq % 50 == 0 {
                events.push(finish(seq));
            } else {
                events.push(note(seq));
            }
        }
        let mut head = summary("Open question");
        head.seq = 500;
        head.question = Some(qid);
        copies.saves(thread(2)).closes(Some(Copy {
            summary: head,
            events,
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: false,
        }));
        let (opened, _) = copies.open(thread(2));
        let opened = opened.unwrap();
        assert!(
            opened
                .events
                .iter()
                .any(|event| matches!(event.kind, EventKind::Asked { id, .. } if id == qid)),
            "open question must stay in initial window, first seq was {}",
            opened.events[0].seq
        );

        let sid = SecretRequestId::made_at(9);
        let req = SecretRequest {
            id: sid,
            name: "API_KEY".into(),
            why: "test".into(),
            minutes: 60,
        };
        let mut events = vec![];
        for seq in 1..=500 {
            if seq == 120 {
                events.push(Event {
                    seq,
                    at_ms: seq,
                    kind: EventKind::SecretAsked(req.clone()),
                });
            } else if seq % 50 == 0 {
                events.push(finish(seq));
            } else {
                events.push(note(seq));
            }
        }
        let mut head = summary("Open secret");
        head.seq = 500;
        head.secret = Some(req);
        copies.saves(thread(3)).closes(Some(Copy {
            summary: head,
            events,
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: false,
        }));
        let (opened, _) = copies.open(thread(3));
        let opened = opened.unwrap();
        assert!(
            opened
                .events
                .iter()
                .any(|event| matches!(&event.kind, EventKind::SecretAsked(r) if r.id == sid)),
            "open secret must stay in initial window, first seq was {}",
            opened.events[0].seq
        );

        let mid = MessageId::made_at(11);
        let mut events = vec![];
        for seq in 1..=500 {
            if seq == 130 {
                events.push(Event {
                    seq,
                    at_ms: seq,
                    kind: EventKind::UserMessage {
                        id: mid,
                        content: vec![Block::text("queued earlier")],
                        device: None,
                        queued: true,
                        from: None,
                        artifact: None,
                        reply_to: None,
                    },
                });
            } else if seq == 490 {
                events.push(finish(seq));
            } else if seq == 491 {
                events.push(Event {
                    seq,
                    at_ms: seq,
                    kind: EventKind::Delivered {
                        messages: vec![mid],
                        answers: vec![],
                    },
                });
            } else if seq % 50 == 0 && seq < 490 {
                events.push(finish(seq));
            } else {
                events.push(note(seq));
            }
        }
        let mut head = summary("Delivered queued");
        head.seq = 500;
        copies.saves(thread(4)).closes(Some(Copy {
            summary: head,
            events,
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: false,
        }));
        let (opened, _) = copies.open(thread(4));
        let opened = opened.unwrap();
        assert!(
            opened
                .events
                .iter()
                .any(|event| matches!(event.kind, EventKind::UserMessage { id, .. } if id == mid)),
            "delivered user message must stay in initial window, first seq was {}",
            opened.events[0].seq
        );
    }

    #[test]
    fn opening_outlines_raw_steps_in_finished_turns_and_older_until_fetches_target_in_one_call() {
        use meh_proto::event::{Step, StepKind, StepStatus, TurnEnd, Usage};

        let raw_step = |seq: u64, id: String, status: StepStatus| Event {
            seq,
            at_ms: seq,
            kind: EventKind::Step(Step {
                id,
                kind: StepKind::Run,
                subject: "cargo test".into(),
                status,
                files: vec![],
                result: vec![],
                helper: None,
                tool: None,
                brief: None,
                about: None,
                mcp: None,
            }),
        };

        let copies = ThreadCache::default();
        let mut events = vec![];
        let mut seq = 1u64;
        for turn_idx in 0..40 {
            events.push(Event {
                seq,
                at_ms: seq,
                kind: EventKind::TurnStarted,
            });
            seq += 1;
            for s in 0..30 {
                let id = format!("t{turn_idx}-s{s}");
                events.push(raw_step(seq, id.clone(), StepStatus::Running));
                seq += 1;
                events.push(raw_step(seq, id, StepStatus::Done));
                seq += 1;
            }
            events.push(Event {
                seq,
                at_ms: seq,
                kind: EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
            });
            seq += 1;
        }
        let active_start = seq;
        events.push(Event {
            seq,
            at_ms: seq,
            kind: EventKind::TurnStarted,
        });
        seq += 1;
        events.push(raw_step(seq, "live-1".into(), StepStatus::Running));
        let last_seq = seq;

        let mut head = summary("Raw live cache");
        head.seq = last_seq;
        copies.saves(thread(1)).closes(Some(Copy {
            summary: head,
            events,
            widgets: BTreeMap::new(),
            widgets_through: 0,
            is_another_apps: false,
        }));

        let (opened, _) = copies.open(thread(1));
        let opened = opened.unwrap();
        assert_eq!(opened.seq(), last_seq);
        assert!(
            opened
                .events
                .iter()
                .any(|event| matches!(event.kind, EventKind::Skipped(_))),
            "finished raw turns should be outlined into Skipped"
        );
        assert!(
            opened
                .events
                .iter()
                .any(|event| event.seq >= active_start && matches!(event.kind, EventKind::Step(_))),
            "active running turn steps must remain intact"
        );

        let before = opened.before().expect("older turns remain");
        let older = copies
            .older(thread(1), before, Some(50))
            .expect("older chunk down to 50");
        assert!(older.first().unwrap().seq <= 50);
        assert_eq!(older.last().unwrap().last_seq() + 1, before);
        assert!(
            older
                .iter()
                .any(|event| matches!(event.kind, EventKind::Skipped(_))),
            "finished raw turns in older chunk should also be outlined"
        );

        let skipped_seq = opened
            .events
            .iter()
            .find_map(|event| matches!(event.kind, EventKind::Skipped(_)).then_some(event.seq))
            .expect("outlined skipped seq");
        let local_turn = copies
            .turn_at(thread(1), skipped_seq)
            .expect("raw cached turn should expand locally");
        assert!(local_turn.events.len() > 2);
        assert!(
            local_turn
                .events
                .iter()
                .any(|event| matches!(event.kind, EventKind::Step(_)))
        );

        let outlined_only =
            Copy::from(page(10, None, vec![vec![note(1), skipped(2, 9), note(10)]]));
        copies.saves(thread(2)).closes(Some(outlined_only));
        assert!(copies.turn_at(thread(2), 5).is_none());
    }

    #[test]
    fn widgets_persist_across_reopen_and_span_updates() {
        use meh_proto::widget::{Widget, WidgetBlock};

        let widget = |title: &str| Widget {
            title: title.into(),
            link: None,
            blocks: vec![WidgetBlock::Quiet { text: "ok".into() }],
        };

        let copies = ThreadCache::default();
        let mut first_page = page(10, None, vec![vec![note(1), skipped(2, 9), note(10)]]);
        first_page.widgets.insert(3, widget("MEH-1"));
        first_page.widgets.insert(7, widget("MEH-2"));
        let copy = Copy::from(first_page);
        copies.saves(thread(1)).closes(Some(copy));

        let (opened, _) = copies.open(thread(1));
        let opened = opened.unwrap();
        assert_eq!(opened.widgets.len(), 2);
        assert_eq!(opened.widgets[&3].title, "MEH-1");
        assert_eq!(opened.widgets[&7].title, "MEH-2");

        let mut newer_page = page(
            15,
            Some(10),
            vec![vec![note(11), skipped(12, 14), note(15)]],
        );
        newer_page.widgets.insert(13, widget("MEH-3"));
        newer_page.widgets_complete = true;
        let log: LogOf<Conversations> = copies.local().log();
        let widgets: Items<Widgets> = copies.local().items();
        let range = page_range(&newer_page);
        copies.came(
            thread(1),
            &log,
            &widgets,
            Copy::from(newer_page),
            true,
            range,
        );

        let (reopened, _) = copies.open(thread(1));
        let reopened = reopened.unwrap();
        assert_eq!(
            reopened.widgets.get(&3).map(|w| w.title.as_str()),
            Some("MEH-1")
        );
        assert_eq!(
            reopened.widgets.get(&13).map(|w| w.title.as_str()),
            Some("MEH-3")
        );

        let incomplete_refresh = page(15, None, vec![vec![note(1), skipped(2, 14), note(15)]]);
        let range = page_range(&incomplete_refresh);
        copies.came(
            thread(1),
            &log,
            &widgets,
            Copy::from(incomplete_refresh),
            false,
            range,
        );
        let (after_incomplete, _) = copies.open(thread(1));
        let after_incomplete = after_incomplete.unwrap();
        assert_eq!(
            after_incomplete.widgets.get(&3).map(|w| w.title.as_str()),
            Some("MEH-1")
        );
        assert_eq!(
            after_incomplete.widgets.get(&13).map(|w| w.title.as_str()),
            Some("MEH-3")
        );

        let complete_empty = page(
            15,
            Some(10),
            vec![vec![note(11), skipped(12, 14), note(15)]],
        );
        let range = page_range(&complete_empty);
        copies.came(
            thread(1),
            &log,
            &widgets,
            Copy::from(complete_empty),
            true,
            range,
        );
        let (after_complete, _) = copies.open(thread(1));
        let after_complete = after_complete.unwrap();
        assert_eq!(
            after_complete.widgets.get(&3).map(|w| w.title.as_str()),
            Some("MEH-1")
        );
        assert_eq!(after_complete.widgets.get(&13), None);

        let stale_log: LogOf<Conversations> = copies.local().log();
        let stale_widgets: Items<Widgets> = copies.local().items();
        copies.is_cleared();
        let mut stale_page = page(15, None, vec![vec![note(1), skipped(2, 14), note(15)]]);
        stale_page.widgets.insert(3, widget("STALE"));
        copies.came(
            thread(1),
            &stale_log,
            &stale_widgets,
            Copy::from(stale_page),
            true,
            Some((1, 15)),
        );
        let (after_clear, _) = copies.open(thread(1));
        assert!(after_clear.is_none());
        let fresh_widgets: Items<Widgets> = copies.local().items();
        assert!(fresh_widgets.get(&thread(1)).is_none());

        let folder = meh_testing::TestDir::new();
        let disk = LocalStore::open(&folder);
        let disk_copies = ThreadCache::on(&disk);
        let saves = disk_copies.saves(thread(9));
        saves.merge_widgets(&BTreeMap::from([(1, widget("W-1"))]), false, None, None);
        saves.merge_widgets(&BTreeMap::from([(2, widget("W-2"))]), false, None, Some(2));
        disk.waits();
        let saved = saves.saved_widgets();
        assert_eq!(saved.by_seq.get(&1).map(|w| w.title.as_str()), Some("W-1"));
        assert_eq!(saved.by_seq.get(&2).map(|w| w.title.as_str()), Some("W-2"));
        assert_eq!(saved.through, 2);

        let mut old_copy = Copy::from(page(10, Some(5), vec![vec![note(5), note(10)]]));
        old_copy.widgets.insert(2, widget("STALE-OLD"));
        let mut authoritative_older = page(4, None, vec![vec![note(1), note(4)]]);
        authoritative_older.widgets_complete = true;
        old_copy.put_older(authoritative_older);
        assert_eq!(old_copy.widgets.get(&2), None);
    }
}
