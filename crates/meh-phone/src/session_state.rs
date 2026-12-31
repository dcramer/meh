use meh_client::{
    session_restore::{Left, to_reopen},
    sidebar::is_archived,
    webview_outbound::ConversationView,
};
use meh_link::{api::Index, keys::replace_private};
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    thread: Option<ThreadId>,
    was_over: bool,
    is_covered: bool,
    left_ms: Option<u64>,
    used_ms: u64,
    #[serde(rename = "space_transcript")]
    shows_transcript: bool,
}

#[derive(Default)]
pub struct Last {
    file: Option<PathBuf>,
    kept: Kept,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("last.json")
}

impl Last {
    pub fn load(file: PathBuf) -> Self {
        let kept = std::fs::read(&file).ok();
        let kept = kept.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            file: Some(file),
            kept: kept.unwrap_or_default(),
        }
    }

    pub fn left(&self) -> Option<Left> {
        Some(Left {
            at_ms: self.kept.left_ms?,
            used_ms: self.kept.used_ms,
            was_over: self.kept.was_over,
        })
    }

    pub fn thread(&self) -> Option<ThreadId> {
        self.kept.thread
    }

    pub fn is_covered(&self) -> bool {
        self.kept.is_covered
    }

    pub fn is_used(&mut self, now_ms: u64) {
        self.kept.used_ms = now_ms;
    }

    pub fn conversation_view(&self) -> ConversationView {
        ConversationView::of(self.kept.shows_transcript)
    }

    pub fn set_shows_transcript(&mut self, on: bool) {
        if self.kept.shows_transcript == on {
            return;
        }
        self.kept.shows_transcript = on;
        self.save();
    }

    pub fn leaves(&mut self, index: &Index, open: Option<ThreadId>, is_covered: bool, now_ms: u64) {
        let thread = to_reopen(index, open, self.kept.thread);
        self.kept = Kept {
            thread,
            was_over: thread.is_some_and(|thread| is_archived(index, thread)),
            is_covered,
            left_ms: Some(now_ms),
            used_ms: self.kept.used_ms,
            shows_transcript: self.kept.shows_transcript,
        };
        self.save();
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let kept = serde_json::to_vec(&self.kept).map_err(std::io::Error::other);
        if let Err(error) = kept.and_then(|kept| replace_private(file, &kept)) {
            meh_telemetry::report!(error, "couldn't keep which thread was open");
        }
    }

    pub fn forget(&mut self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
        self.kept = Kept::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_persists_and_survives_leaves() {
        let dir = meh_testing::TestDir::new();
        let path = file(dir.as_path());
        std::fs::write(&path, r#"{"space_transcript":true}"#).unwrap();
        assert_eq!(
            Last::load(path.clone()).conversation_view(),
            ConversationView::Transcript,
            "a view chosen when only Spaces had one still counts"
        );
        std::fs::remove_file(&path).unwrap();
        let mut last = Last::load(path.clone());
        assert_eq!(last.conversation_view(), ConversationView::Summary);

        last.set_shows_transcript(true);
        assert_eq!(
            Last::load(path.clone()).conversation_view(),
            ConversationView::Transcript
        );

        last.leaves(&Index::default(), None, false, 1_000);
        assert_eq!(
            Last::load(path.clone()).conversation_view(),
            ConversationView::Transcript
        );

        last.set_shows_transcript(false);
        assert_eq!(
            Last::load(path).conversation_view(),
            ConversationView::Summary
        );
    }
}
