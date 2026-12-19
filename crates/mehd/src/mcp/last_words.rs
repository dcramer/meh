use super::hidden::Hidden;
use crate::rpc::{self, Said};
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

#[derive(Clone, Default)]
pub struct Words {
    hidden: Hidden,
    lines: Arc<Mutex<VecDeque<String>>>,
}

impl Words {
    pub fn without(hidden: Hidden) -> Self {
        Self {
            hidden,
            lines: Arc::default(),
        }
    }

    pub fn hidden(&self) -> &Hidden {
        &self.hidden
    }

    fn hear(&self, name: &str, said: &Said) {
        let line = match said {
            Said::Line(line) => self.hidden.out_of(line),
            Said::StartOfALine(start) => self.hidden.out_of_the_start_of(start),
        };
        rpc::log_error(name, &line);
        let mut lines = self.lines.lock().unwrap();
        lines.push_back(shortened(&line, LONGEST_LINE));
        let mut size: usize = lines.iter().map(|line| line.len() + 1).sum();
        while (size > MOST_KEPT || lines.len() > MOST_LINES)
            && let Some(first) = lines.pop_front()
        {
            size -= first.len() + 1;
        }
    }

    pub fn so_far(&self) -> String {
        let lines = self.lines.lock().unwrap();
        lines.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

pub struct LastWords {
    words: Words,
    hearing: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl LastWords {
    pub fn of(name: &str, words: &Words, errors: impl AsyncRead + Unpin + Send + 'static) -> Self {
        words.lines.lock().unwrap().clear();
        let (name, hears) = (name.to_owned(), words.clone());
        let hearing = rpc::each_line_or_its_start(errors, move |said| hears.hear(&name, &said));
        Self {
            words: words.clone(),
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
        self.words.so_far()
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
        let words = Words::without(Hidden::new(&[secret.to_owned()], None));
        let errors = std::io::Cursor::new(text.into_bytes());
        let last_words = LastWords::of("notes", &words, errors);
        last_words.once_it_stopped().await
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

    #[tokio::test]
    async fn a_secret_across_the_end_of_an_endless_line_isnt_kept_in_parts() {
        let secret = "ntn-a-long-secret-one";
        let longest = usize::try_from(rpc::LONGEST_LOGGED).unwrap();
        for before_the_end in 1..secret.len() {
            let filler = "x".repeat(longest - before_the_end);
            let said = printed(secret, format!("{filler}{secret} and more\nnext\n")).await;
            assert!(said.ends_with("x…\nnext"), "{said}");
            assert!(!said.contains("ntn") && !said.contains("one"));
        }
    }
}
