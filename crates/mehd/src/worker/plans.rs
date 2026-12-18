use super::{Result, Shared, Worker};
use meh_proto::{
    event::{EventKind, PlanItem, PlanStatus},
    id::ThreadId,
};

pub fn advanced(mut steps: Vec<PlanItem>) -> Vec<PlanItem> {
    let is = |status: PlanStatus| move |step: &PlanItem| step.status == status;
    let doing = steps.iter().position(is(PlanStatus::Doing));
    if let Some(doing) = doing {
        steps[doing].status = PlanStatus::Done;
    }
    let after = doing.map_or(0, |doing| doing + 1);
    let next = steps[after..].iter().position(is(PlanStatus::Pending));
    let next = next.map(|next| after + next);
    if let Some(next) = next.or_else(|| steps.iter().position(is(PlanStatus::Pending))) {
        steps[next].status = PlanStatus::Doing;
    }
    steps
}

pub fn with_the_last_step_done(mut steps: Vec<PlanItem>) -> Option<Vec<PlanItem>> {
    let last = steps.last_mut()?;
    let was_doing = last.status == PlanStatus::Doing;
    last.status = PlanStatus::Done;
    let is_done = steps.iter().all(|step| step.status == PlanStatus::Done);
    (was_doing && is_done).then_some(steps)
}

impl Shared {
    pub(super) fn plan_of_this_turn(&self, thread: ThreadId) -> Result<Option<Vec<PlanItem>>> {
        let (plan, began) = self.store.with(|store| {
            let began = store.last_of(thread, "turn_started")?;
            Ok::<_, crate::store::StoreError>((store.last_of(thread, "plan")?, began))
        })?;
        let began = began.map_or(0, |event| event.seq);
        Ok(match plan {
            Some(event) if event.seq > began => match event.kind {
                EventKind::Plan { items } => Some(items),
                _ => None,
            },
            _ => None,
        })
    }
}

impl Worker {
    pub fn plan(&self, thread: ThreadId) -> Result<Vec<PlanItem>> {
        let last = self
            .shared
            .store
            .with(|store| store.last_of(thread, "plan"))?;
        Ok(match last.map(|event| event.kind) {
            Some(EventKind::Plan { items }) => items,
            _ => vec![],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PlanStatus::{Doing, Done, Pending};

    fn steps(all: &[PlanStatus]) -> Vec<PlanItem> {
        let step = |status: &PlanStatus| PlanItem {
            text: "A step".into(),
            status: *status,
        };
        all.iter().map(step).collect()
    }

    #[test]
    fn the_next_step_begins_when_one_is_done() {
        let next = |all: &[PlanStatus]| advanced(steps(all));
        assert_eq!(next(&[Doing, Pending]), steps(&[Done, Doing]));
        assert_eq!(next(&[Pending, Pending]), steps(&[Doing, Pending]));
        assert_eq!(next(&[Pending, Doing]), steps(&[Doing, Done]));
        assert_eq!(next(&[Done, Doing]), steps(&[Done, Done]));
        assert_eq!(next(&[]), []);
    }

    #[test]
    fn only_a_plan_thats_all_but_done_is_finished() {
        let end = |all: &[PlanStatus]| with_the_last_step_done(steps(all));
        assert_eq!(end(&[Done, Doing]), Some(steps(&[Done, Done])));
        assert_eq!(end(&[Doing, Pending]), None);
        assert_eq!(end(&[Pending, Doing]), None);
        assert_eq!(end(&[Done, Done]), None, "nothing changed");
        assert_eq!(end(&[]), None);
    }
}
