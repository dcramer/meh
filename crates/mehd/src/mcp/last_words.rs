use super::hidden::Hidden;
use crate::rpc;
use meh_link::seen;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::AsyncRead, task::JoinHandle, time::timeout};

pub const MOST_KEPT: usize = 2 * 1024;
const MOST_LINES: usize = 20;
const LONGEST_LINE: usize = 400;
const LAST_ONES_ARRIVE: Duration = Duration::from_secs(1);

pub struct LastWords {
    said: Arc<Mutex<VecDeque<String>>>,
    hearing: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl LastWords {
    pub fn of(name: &str, hidden: Hidden, errors: impl AsyncRead + Unpin + Send + 'static) -> Self {
        let said: Arc<Mutex<VecDeque<String>>> = Arc::default();
        let (name, keep) = (name.to_owned(), said.clone());
        let hearing = rpc::each_line_said(errors, move |line| {
            let line = hidden.out_of(&seen::line(&line));
            rpc::log_error(&name, &line);
            let mut said = keep.lock().unwrap();
            said.push_back(shortened(&line, LONGEST_LINE));
            let mut size: usize = said.iter().map(|line| line.len() + 1).sum();
            while (size > MOST_KEPT || said.len() > MOST_LINES)
                && let Some(first) = said.pop_front()
            {
                size -= first.len() + 1;
            }
        });
        Self {
            said,
            hearing: tokio::sync::Mutex::new(Some(tokio::spawn(hearing))),
        }
    }

    pub async fn once_it_stopped(&self) -> String {
        let mut hearing = self.hearing.lock().await;
        if let Some(until_the_end) = hearing.as_mut()
            && timeout(LAST_ONES_ARRIVE, until_the_end).await.is_ok()
        {
            *hearing = None;
        }
        let said = self.said.lock().unwrap();
        said.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

pub fn shortened(text: &str, longest: usize) -> String {
    if text.len() <= longest {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(longest);
    format!("{}…", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn printed(secret: &str, text: String) -> String {
        let hidden = Hidden::new(&[secret.to_owned()]);
        let errors = std::io::Cursor::new(text.into_bytes());
        LastWords::of("notes", hidden, errors)
            .once_it_stopped()
            .await
    }

    #[tokio::test]
    async fn only_the_last_lines_are_kept_and_none_is_long() {
        let lines = (1..=500).map(|at| format!("line {at}\n"));
        let said = printed("", lines.collect()).await;
        assert_eq!(said.lines().count(), MOST_LINES);
        assert!(said.ends_with("line 499\nline 500"));
        let wide = format!("{}\n", "x".repeat(LONGEST_LINE)).repeat(MOST_LINES);
        let said = printed("", wide).await;
        assert!(said.len() > LONGEST_LINE && said.len() <= MOST_KEPT);
        let said = printed("", format!("{}\n", "é".repeat(5_000))).await;
        assert!(said.len() < LONGEST_LINE + 4 && said.ends_with("é…"));
    }

    #[tokio::test]
    async fn a_secret_is_gone_before_a_line_is_cut_or_anything_is_kept() {
        let secret = "ntn-a-long-secret-one";
        let filler = "x".repeat(LONGEST_LINE - 5);
        let said = printed(
            secret,
            format!("{filler}{secret}\nkey \u{1b}[31m{secret}\u{1b}[0m\n"),
        );
        let said = said.await;
        assert!(!said.contains("ntn-"), "{said}");
        assert!(said.ends_with("key •••"));
        let hidden_in_plain_sight = "ntn-a-\u{200b}long-secret-one";
        assert_eq!(
            printed(secret, hidden_in_plain_sight.to_owned()).await,
            "•••"
        );
    }
}
