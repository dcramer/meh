//! Terminals, shared by every app that has them open (GW7).
//!
//! mehd keeps the raw output and each app draws it, so an app that opens a terminal
//! late replays what's kept and ends up with the same screen.

use crate::processes::Environment;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex},
};

/// Output kept for replay. A build log can be huge, and nobody scrolls that far.
const KEPT: usize = 512 * 1024;

struct Terminal {
    master: Box<dyn MasterPty + Send>,
    /// Typing goes through a thread of its own, because writing blocks when the
    /// program isn't reading.
    typing: std::sync::mpsc::Sender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    kept: Arc<Mutex<Kept>>,
    size: (u16, u16),
}

#[derive(Default)]
struct Kept {
    bytes: VecDeque<u8>,
    /// How much has ever been written.
    end: u64,
}

/// Told which terminal, how much came before, and what's new. Nothing new means it
/// closed.
type Listener = Arc<dyn Fn(&str, u64, &[u8]) + Send + Sync>;

pub struct Terminals {
    open: Arc<Mutex<HashMap<String, Terminal>>>,
    listener: Listener,
}

pub struct Start<'a> {
    /// Empty for the person's own shell.
    pub command: &'a [String],
    pub folder: &'a Path,
    pub environment: &'a Environment,
}

fn size((rows, cols): (u16, u16)) -> PtySize {
    PtySize {
        rows: rows.max(1),
        cols: cols.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl Terminals {
    /// `listener` hears all output as it comes. It must not block for long.
    pub fn new(listener: impl Fn(&str, u64, &[u8]) + Send + Sync + 'static) -> Self {
        Self {
            open: Arc::default(),
            listener: Arc::new(listener),
        }
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.open.lock().unwrap().contains_key(id)
    }

    /// Does nothing if it's already open.
    pub fn start(&self, id: &str, start: &Start<'_>) -> Result<(), String> {
        let mut open = self.open.lock().unwrap();
        if open.contains_key(id) {
            return Ok(());
        }
        let first = (24, 80);
        let say = |error: anyhow::Error| format!("couldn't open a terminal: {error}");
        let pair = native_pty_system().openpty(size(first)).map_err(say)?;
        let mut command = match start.command {
            [] => CommandBuilder::new_default_prog(),
            [program, args @ ..] => {
                let mut command = CommandBuilder::new(program);
                command.args(args);
                command
            }
        };
        command.cwd(start.folder);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        for (name, value) in start.environment {
            command.env(name, value);
        }
        let mut child = pair.slave.spawn_command(command).map_err(say)?;
        // Held open, it would keep the terminal alive after the program ends.
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(say)?;
        let mut writer = pair.master.take_writer().map_err(say)?;
        let (typing, typed) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(bytes) = typed.recv() {
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    return;
                }
            }
        });
        let kept = Arc::<Mutex<Kept>>::default();
        let killer = child.clone_killer();
        let (name, keep, listener, all) = (
            id.to_owned(),
            kept.clone(),
            self.listener.clone(),
            self.open.clone(),
        );
        std::thread::spawn(move || {
            let mut buffer = [0; 16 * 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let at = {
                            let mut kept = keep.lock().unwrap();
                            kept.bytes.extend(&buffer[..n]);
                            let excess = kept.bytes.len().saturating_sub(KEPT);
                            kept.bytes.drain(..excess);
                            kept.end += n as u64;
                            kept.end - n as u64
                        };
                        listener(&name, at, &buffer[..n]);
                    }
                }
            }
            let _ = child.wait();
            all.lock().unwrap().remove(&name);
            listener(&name, 0, b"");
        });
        let master = pair.master;
        open.insert(
            id.to_owned(),
            Terminal {
                master,
                typing,
                killer,
                kept,
                size: first,
            },
        );
        Ok(())
    }

    /// What's kept, and where it ends. Output announced from before then is already
    /// in it.
    pub fn replay(&self, id: &str) -> Option<(Vec<u8>, u64)> {
        let kept = self.open.lock().unwrap().get(id)?.kept.clone();
        let kept = kept.lock().unwrap();
        Some((kept.bytes.iter().copied().collect(), kept.end))
    }

    pub fn write(&self, id: &str, bytes: Vec<u8>) -> Result<(), String> {
        let open = self.open.lock().unwrap();
        let terminal = open.get(id).ok_or("that terminal has closed")?;
        terminal
            .typing
            .send(bytes)
            .map_err(|_| "that terminal has closed".to_owned())
    }

    pub fn resize(&self, id: &str, rows: u16, columns: u16) {
        if let Some(terminal) = self.open.lock().unwrap().get_mut(id)
            && terminal.size != (rows, columns)
        {
            terminal.size = (rows, columns);
            let _ = terminal.master.resize(size(terminal.size));
        }
    }

    pub fn close(&self, id: &str) {
        if let Some(mut terminal) = self.open.lock().unwrap().remove(id) {
            let _ = terminal.killer.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn typing_output_replay_and_the_end() {
        let (heard, hear) = mpsc::channel();
        let terminals = Terminals::new(move |_, _, bytes| drop(heard.send(bytes.to_vec())));
        let command = [
            "sh",
            "-c",
            "echo \"$HI\"; stty size; read name; echo hello $name",
        ];
        let command = command.map(str::to_owned);
        let environment = Environment::from([("HI".to_owned(), "hi there".to_owned())]);
        let start = Start {
            command: &command,
            folder: Path::new("/"),
            environment: &environment,
        };
        terminals.start("t", &start).unwrap();
        let until = |seen: &mut String, wanted: &str| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !seen.contains(wanted) {
                let left = deadline.saturating_duration_since(Instant::now());
                let bytes = hear
                    .recv_timeout(left)
                    .unwrap_or_else(|_| panic!("no {wanted}: {seen}"));
                assert!(!bytes.is_empty(), "ended without {wanted}: {seen}");
                seen.push_str(&String::from_utf8_lossy(&bytes));
            }
        };
        let mut seen = String::new();
        until(&mut seen, "24 80");
        assert!(seen.contains("hi there"));
        let (replay, end) = terminals.replay("t").unwrap();
        // The line may have ended since.
        assert!(
            replay.starts_with(seen.as_bytes()),
            "the same for a late app"
        );
        assert_eq!(end, replay.len() as u64);
        terminals.write("t", b"dana\n".to_vec()).unwrap();
        until(&mut seen, "hello dana");
        while !hear
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .is_empty()
        {}
        assert!(!terminals.is_open("t"));
        assert!(terminals.write("t", vec![]).is_err());
    }
}
