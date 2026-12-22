use crate::sidebar::archiving_stops;
use meh_link::api::Index;
use meh_proto::id::ThreadId;

#[derive(Debug, PartialEq)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub button: &'static str,
}

pub fn before_archiving(index: &Index, thread: ThreadId) -> Option<Question> {
    let text = archiving_stops(index, thread)?;
    let listed = index.threads.get(&thread)?;
    Some(Question {
        title: format!("Archive “{}”?", listed.summary.title),
        text,
        button: "Stop and archive",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_testing::Pretend as _;

    #[test]
    fn archiving_asks_only_before_it_stops_something() {
        let mut bench = Bench::new();
        let race = bench.thread("Fix the race", |_| {});
        assert_eq!(before_archiving(&bench.index, race), None);
        let listed = bench.index.threads.get_mut(&race).unwrap();
        listed.changes(|s| s.pretend("running", true));
        let asks = Question {
            title: "Archive “Fix the race”?".into(),
            text: "It's running.".into(),
            button: "Stop and archive",
        };
        assert_eq!(before_archiving(&bench.index, race), Some(asks));
    }
}
