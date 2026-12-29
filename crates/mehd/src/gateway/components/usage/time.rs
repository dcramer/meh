use meh_link::api::{
    Threads, family,
    usage::{SpentOn, Stretch},
};
use meh_proto::{
    id::ThreadId,
    thread::{ActiveTurn, Does},
};

const TOO_SHORT_TO_COUNT_MS: u64 = 1000;

#[derive(Clone, Debug, PartialEq)]
pub struct Past {
    pub thread: ThreadId,
    pub ended_ms: u64,
    pub turn: ActiveTurn,
}

struct Spans {
    now_ms: u64,
    all: Vec<(SpentOn, u64, u64)>,
}

impl Spans {
    fn add(&mut self, spent: SpentOn, from_ms: u64, to_ms: u64) {
        let to_ms = to_ms.min(self.now_ms);
        if from_ms < to_ms {
            self.all.push((spent, from_ms, to_ms));
        }
    }

    fn add_turn(&mut self, turn: &ActiveTurn, ended_ms: u64) {
        let mut from_ms = turn.began_ms;
        for rest in &turn.rests {
            let to_ms = rest.to_ms.unwrap_or(ended_ms);
            self.add(SpentOn::Work, from_ms, rest.from_ms);
            if rest.for_you {
                self.add(SpentOn::You, rest.from_ms, to_ms);
            }
            from_ms = to_ms;
        }
        self.add(SpentOn::Work, from_ms, ended_ms);
    }

    fn between(self, from_ms: u64, to_ms: u64) -> Vec<Stretch> {
        let ends = self.all.iter().flat_map(|(_, from, to)| [*from, *to]);
        let within = |at: &u64| (from_ms..to_ms).contains(at);
        let mut edges: Vec<_> = ends.filter(within).chain([from_ms, to_ms]).collect();
        edges.sort_unstable();
        edges.dedup();
        let mut all = self.all;
        all.sort_unstable_by_key(|(_, from, _)| *from);
        let mut coming = all.into_iter().peekable();
        let mut open: Vec<(SpentOn, u64)> = vec![];
        let mut found: Vec<Stretch> = vec![];
        for pair in edges.windows(2) {
            let (from_ms, to_ms) = (pair[0], pair[1]);
            while let Some((spent, _, to)) = coming.next_if(|(_, from, _)| *from <= from_ms) {
                open.push((spent, to));
            }
            open.retain(|(_, to)| *to > from_ms);
            let spent = open.iter().map(|(spent, _)| *spent).min();
            let spent = spent.unwrap_or(SpentOn::Waiting);
            match found.last_mut() {
                Some(last) if last.spent == spent => last.to_ms = Some(to_ms),
                _ => found.push(Stretch {
                    spent,
                    from_ms,
                    to_ms: Some(to_ms),
                }),
            }
        }
        without_the_shortest(found)
    }
}

fn without_the_shortest(all: Vec<Stretch>) -> Vec<Stretch> {
    let mut kept: Vec<Stretch> = vec![];
    for next in all {
        let lasts = next.to_ms.unwrap_or(next.from_ms) - next.from_ms;
        let is_short = next.spent != SpentOn::Work && lasts < TOO_SHORT_TO_COUNT_MS;
        match kept.last_mut() {
            Some(last) if is_short || last.spent == next.spent => last.to_ms = next.to_ms,
            _ => kept.push(next),
        }
    }
    kept
}

pub fn spent(all: &Threads, thread: ThreadId, past: &[Past], now_ms: u64) -> Vec<Stretch> {
    let mut spans = Spans {
        now_ms,
        all: vec![],
    };
    for it in past {
        spans.add_turn(&it.turn, it.ended_ms);
    }
    let own: Vec<_> = past.iter().filter(|it| it.thread == thread).collect();
    for pair in own.windows(2) {
        if !pair[1].turn.by_itself {
            spans.add(SpentOn::You, pair[0].ended_ms, pair[1].turn.began_ms);
        }
    }
    let last_ended_ms = own.last().map(|it| it.ended_ms);
    let mut goes_on = false;
    for id in std::iter::once(thread).chain(family(all, thread)) {
        let Some(listed) = all.get(&id) else {
            continue;
        };
        let status = &listed.status;
        if let Some(turn) = &listed.summary.pace.turn {
            goes_on = true;
            spans.add_turn(turn, now_ms);
            if let Some(last) = last_ended_ms.filter(|_| id == thread && !turn.by_itself) {
                spans.add(SpentOn::You, last, turn.began_ms);
            }
        } else if let Some(since) = status.needs_since_ms {
            goes_on = true;
            spans.add(SpentOn::You, since, now_ms);
        }
        goes_on |= !matches!(status.does, Does::Nothing | Does::Archived);
    }
    let begins = spans.all.iter().map(|(_, from, _)| *from);
    let Some(from_ms) = begins.chain([thread.created_ms()]).min() else {
        return vec![];
    };
    let ends = spans.all.iter().map(|(_, _, to)| *to).max();
    let to_ms = if goes_on { Some(now_ms) } else { ends };
    let mut found = to_ms.map_or_else(Vec::new, |to_ms| spans.between(from_ms, to_ms));
    if let Some(last) = found.last_mut().filter(|_| goes_on) {
        last.to_ms = None;
    }
    found
}

#[cfg(test)]
mod tests;
