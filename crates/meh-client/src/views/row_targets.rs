use meh_link::api::Index;
use meh_proto::{
    id::ThreadId,
    thread::State,
    ui::{PageDestination, Row},
};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum To {
    Thread(ThreadId),
    View(Value),
    Destination(PageDestination),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Leads {
    pub title: String,
    pub mark: Option<State>,
    pub to: Option<To>,
}

pub fn leads_to(index: &Index, row: &Row) -> Leads {
    let thread = row.thread.as_ref().and_then(|id| id.parse().ok());
    let listed = thread.and_then(|id| index.threads.get(&id));
    let title = listed.map(|its| its.summary.title.clone());
    Leads {
        title: title.unwrap_or_else(|| row.title.clone()),
        mark: listed.map(|its| its.status.state()),
        to: match (&row.thread, thread) {
            (Some(_), thread) => thread.map(To::Thread),
            (None, _) => row
                .destination
                .clone()
                .map(To::Destination)
                .or_else(|| row.open.clone().map(To::View)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use serde_json::json;

    #[test]
    fn a_thread_has_its_own_title_and_mark_and_opens_also_when_it_isnt_listed() {
        let mut bench = Bench::new();
        let listed = bench.thread("Fix the login", |_| {});
        let row = |thread: &str| Row {
            title: "What it was called".to_owned(),
            thread: Some(thread.to_owned()),
            ..Row::default()
        };
        let its = leads_to(&bench.index, &row(&listed.to_string()));
        assert_eq!(its.title, "Fix the login");
        assert!(its.mark.is_some());
        assert_eq!(its.to, Some(To::Thread(listed)));

        let old = ThreadId::made_at(7);
        let its = leads_to(&bench.index, &row(&old.to_string()));
        assert_eq!(its.title, "What it was called");
        assert_eq!((its.mark, its.to), (None, Some(To::Thread(old))));

        let its = leads_to(&bench.index, &row("one from another service"));
        assert_eq!((its.mark, its.to), (None, None));

        let opens = Row {
            open: Some(json!({"at": 1})),
            ..Row::default()
        };
        let its = leads_to(&bench.index, &opens);
        assert_eq!(its.to, Some(To::View(json!({"at": 1}))));
    }
}
