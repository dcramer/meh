use super::{Seen, nodes::ran};
use meh_proto::{
    id::ThreadId,
    thread::{Span, Spent},
    ui::GraphBox,
};

const LANES: usize = 8;
const APART: u64 = 120;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub lane: usize,
    pub from: f32,
    pub to: f32,
    pub is_going: bool,
    pub asks: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moments {
    pub from_ms: u64,
    pub to_ms: u64,
    pub bars: Vec<Bar>,
}

impl Moments {
    pub fn at(&self, part: f32) -> Option<u64> {
        let all = self.to_ms.saturating_sub(self.from_ms) as f64;
        let at = (all * f64::from(part.clamp(0., 1.))) as u64;
        (part < 0.993).then_some(self.from_ms + at)
    }

    pub fn part(&self, at_ms: u64) -> f32 {
        let all = self.to_ms.saturating_sub(self.from_ms).max(1) as f64;
        (at_ms.saturating_sub(self.from_ms) as f64 / all).min(1.) as f32
    }
}

pub fn moments(seen: &Seen, boxes: &[GraphBox]) -> Moments {
    let threads = boxes.iter().filter_map(|it| it.thread);
    let mut all: Vec<Vec<Span>> = threads.map(|thread| spans(seen, thread)).collect();
    all.retain(|spans| !spans.is_empty());
    all.sort_by_key(|spans| spans[0].from_ms);
    let to_ms = seen.now_ms;
    let from_ms = all.first().map_or(to_ms, |spans| spans[0].from_ms);
    let mut moments = Moments {
        from_ms,
        to_ms,
        bars: vec![],
    };
    let apart = to_ms.saturating_sub(from_ms) / APART;
    let mut lanes: Vec<u64> = vec![];
    for spans in all {
        let begins = spans[0].from_ms;
        let ends = spans.last().and_then(|span| span.to_ms).unwrap_or(to_ms);
        let free = lanes.iter().position(|until| until + apart <= begins);
        let lane = free.unwrap_or_else(|| {
            if lanes.len() < LANES {
                lanes.push(0);
                return lanes.len() - 1;
            }
            let first = lanes.iter().enumerate().min_by_key(|(_, until)| **until);
            first.map_or(0, |(at, _)| at)
        });
        lanes[lane] = lanes[lane].max(ends);
        for span in spans {
            moments.bars.push(Bar {
                lane,
                from: moments.part(span.from_ms),
                to: moments.part(span.to_ms.unwrap_or(to_ms)),
                is_going: span.to_ms.is_none(),
                asks: span.is == Spent::Asking,
            });
        }
    }
    moments
}

fn spans(seen: &Seen, thread: ThreadId) -> Vec<Span> {
    let known = seen.trails.get(&thread).map(|trail| trail.spans.clone());
    let known = known.filter(|spans| !spans.is_empty());
    known.unwrap_or_else(|| {
        ran(seen, thread)
            .map(|(from_ms, to_ms)| Span {
                is: Spent::Working,
                from_ms,
                to_ms,
            })
            .into_iter()
            .collect()
    })
}
