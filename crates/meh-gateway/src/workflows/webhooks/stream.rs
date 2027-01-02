use crate::components::webhooks::StreamEvent;
use reqwest::Response;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

const QUIET_FOR: Duration = Duration::from_secs(60);
const LONGEST_LINE: usize = 8 * 1024 * 1024;

pub struct EventStream {
    response: Response,
    buffer: Vec<u8>,
    searched: usize,
    is_skipping: bool,
    heard: Instant,
}

impl EventStream {
    pub fn new(response: Response) -> Self {
        Self {
            response,
            buffer: vec![],
            searched: 0,
            is_skipping: false,
            heard: Instant::now(),
        }
    }

    fn line(&mut self) -> Option<Vec<u8>> {
        loop {
            let unsearched = &self.buffer[self.searched..];
            let Some(at) = unsearched.iter().position(|byte| *byte == b'\n') else {
                self.searched = self.buffer.len();
                if self.buffer.len() > LONGEST_LINE {
                    self.is_skipping = true;
                }
                if self.is_skipping {
                    self.buffer.clear();
                    self.searched = 0;
                }
                return None;
            };
            let end = self.searched + at;
            let mut line: Vec<u8> = self.buffer.drain(..=end).collect();
            self.searched = 0;
            line.pop();
            if !std::mem::take(&mut self.is_skipping) {
                return Some(line);
            }
            tracing::warn!("skipped a webhook that's too large");
        }
    }

    pub async fn next(&mut self) -> Option<StreamEvent> {
        loop {
            while let Some(line) = self.line() {
                if line.is_empty() {
                    continue;
                }
                match serde_json::from_slice(&line) {
                    Ok(event) => return Some(event),
                    Err(_) => tracing::warn!("the webhook relay sent something meh can't read"),
                }
            }
            let chunk = timeout_at(self.heard + QUIET_FOR, self.response.chunk()).await;
            let chunk = chunk.ok()?.ok()??;
            self.heard = Instant::now();
            self.buffer.extend_from_slice(&chunk);
        }
    }
}
