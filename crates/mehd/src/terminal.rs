use crate::{processes, runner::TerminalSpec};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Read, Write},
    sync::{Arc, Mutex},
};

const KEPT: usize = 512 * 1024;

struct Terminal {
    master: Box<dyn MasterPty + Send>,
    typing: std::sync::mpsc::Sender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    kept: Arc<Mutex<Kept>>,
    size: (u16, u16),
}

#[derive(Default)]
struct Kept {
    bytes: VecDeque<u8>,
    end: u64,
}

pub const FIRST_SIZE: (u16, u16) = (24, 80);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replay {
    pub bytes: Vec<u8>,
    pub end: u64,
    pub size: Option<(u16, u16)>,
}

type Listener = Arc<dyn Fn(&str, u64, &[u8]) + Send + Sync>;

pub struct Terminals {
    open: Arc<Mutex<HashMap<String, Terminal>>>,
    succeeded: Arc<Mutex<HashSet<String>>>,
    listener: Listener,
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
    pub fn new(listener: impl Fn(&str, u64, &[u8]) + Send + Sync + 'static) -> Self {
        Self {
            open: Arc::default(),
            succeeded: Arc::default(),
            listener: Arc::new(listener),
        }
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.open.lock().unwrap().contains_key(id)
    }

    pub fn start(&self, spec: &TerminalSpec) -> Result<(), String> {
        let mut open = self.open.lock().unwrap();
        if open.contains_key(&spec.id) {
            return Ok(());
        }
        let say = |error: anyhow::Error| format!("couldn't open a terminal: {error}");
        let pair = native_pty_system().openpty(size(FIRST_SIZE)).map_err(say)?;
        let mut command = match &spec.command[..] {
            [] => CommandBuilder::new_default_prog(),
            [program, args @ ..] => {
                let mut command = CommandBuilder::new(program);
                command.args(args);
                command
            }
        };
        command.cwd(&spec.folder);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        for name in &spec.removed_env {
            command.env_remove(name);
        }
        for (name, value) in &spec.environment {
            command.env(name, value);
        }
        let mut child = pair.slave.spawn_command(command).map_err(say)?;
        processes::started(child.process_id(), &spec.environment);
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
        let (name, keep, listener, all, succeeded) = (
            spec.id.clone(),
            kept.clone(),
            self.listener.clone(),
            self.open.clone(),
            self.succeeded.clone(),
        );
        let is_a_command = !spec.command.is_empty();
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
            let has_worked = child.wait().is_ok_and(|status| status.success());
            if is_a_command && has_worked {
                succeeded.lock().unwrap().insert(name.clone());
            }
            all.lock().unwrap().remove(&name);
            listener(&name, 0, b"");
        });
        let master = pair.master;
        open.insert(
            spec.id.clone(),
            Terminal {
                master,
                typing,
                killer,
                kept,
                size: FIRST_SIZE,
            },
        );
        Ok(())
    }

    pub fn has_succeeded(&self, id: &str) -> bool {
        self.succeeded.lock().unwrap().contains(id)
    }

    pub fn take_success(&self, id: &str) -> bool {
        self.succeeded.lock().unwrap().remove(id)
    }

    pub fn replay(&self, id: &str) -> Option<Replay> {
        let (kept, size) = {
            let open = self.open.lock().unwrap();
            let terminal = open.get(id)?;
            (terminal.kept.clone(), terminal.size)
        };
        let kept = kept.lock().unwrap();
        Some(Replay {
            bytes: kept.bytes.iter().copied().collect(),
            end: kept.end,
            size: Some(size),
        })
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

    pub fn list_open(&self) -> Vec<(String, u64)> {
        self.open
            .lock()
            .unwrap()
            .iter()
            .map(|(id, terminal)| (id.clone(), terminal.kept.lock().unwrap().end))
            .collect()
    }

    pub fn list_succeeded(&self) -> Vec<String> {
        self.succeeded.lock().unwrap().iter().cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.open.lock().unwrap().is_empty() && self.succeeded.lock().unwrap().is_empty()
    }

    pub fn close_all(&self) {
        let mut all = std::mem::take(&mut *self.open.lock().unwrap());
        for (_, mut terminal) in all.drain() {
            let _ = terminal.killer.kill();
        }
        self.succeeded.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn typing_output_replay_and_the_end() {
        let (heard, hear) = mpsc::channel();
        let terminals = Terminals::new(move |_, _, bytes| drop(heard.send(bytes.to_vec())));
        let command = [
            "sh",
            "-c",
            "echo \"$HI\"; stty size; read name; echo hello $name",
        ];
        let spec = TerminalSpec {
            id: "t".to_owned(),
            command: command.map(str::to_owned).to_vec(),
            folder: "/".into(),
            environment: [("HI".to_owned(), "hi there".to_owned())].into(),
            removed_env: vec![],
        };
        terminals.start(&spec).unwrap();
        let until = |seen: &mut String, wanted: &str| {
            let look = || {
                if let Ok(bytes) = hear.try_recv() {
                    assert!(!bytes.is_empty(), "ended without {wanted}: {seen}");
                    seen.push_str(&String::from_utf8_lossy(&bytes));
                }
                seen.clone()
            };
            meh_testing::blocks_until(look, |seen| seen.contains(wanted));
        };
        let mut seen = String::new();
        until(&mut seen, "24 80");
        assert!(seen.contains("hi there"));
        let Replay {
            bytes: replay,
            end,
            size,
        } = terminals.replay("t").unwrap();
        assert_eq!(size, Some((24, 80)));
        assert!(
            replay.starts_with(seen.as_bytes()),
            "the same for a late app"
        );
        assert_eq!(end, replay.len() as u64);
        terminals.write("t", b"dana\n".to_vec()).unwrap();
        until(&mut seen, "hello dana");
        while !meh_testing::next_from(&hear).is_empty() {}
        assert!(!terminals.is_open("t"));
        assert!(terminals.write("t", vec![]).is_err());
        assert!(terminals.take_success("t"));
        assert!(!terminals.take_success("t"), "only once");
    }

    #[test]
    fn a_shell_that_was_left_leaves_nothing_behind() {
        let (heard, hear) = mpsc::channel();
        let terminals = Terminals::new(move |_, _, bytes| {
            heard.send(bytes.is_empty()).unwrap();
        });
        let spec = TerminalSpec {
            id: "t".to_owned(),
            command: vec![],
            folder: "/".into(),
            environment: [("SHELL".to_owned(), "/bin/sh".to_owned())].into(),
            removed_env: vec![],
        };
        terminals.start(&spec).unwrap();
        terminals.write("t", b"exit 0\n".to_vec()).unwrap();
        while !meh_testing::next_from(&hear) {}
        assert!(terminals.is_empty());
    }
    #[test]
    fn removed_env_unsets_inherited_variables() {
        let (heard, hear) = mpsc::channel();
        let terminals = Terminals::new(move |_, _, bytes| drop(heard.send(bytes.to_vec())));
        let spec = TerminalSpec {
            id: "t".to_owned(),
            command: [
                "sh",
                "-c",
                "printf 'USER=[%s] KEEP=[%s]\n' \"${USER:-}\" \"${KEEP:-}\"",
            ]
            .map(str::to_owned)
            .to_vec(),
            folder: "/".into(),
            environment: [("KEEP".to_owned(), "yes".to_owned())].into(),
            removed_env: vec!["USER".to_owned()],
        };
        terminals.start(&spec).unwrap();
        let mut seen = String::new();
        loop {
            let bytes = meh_testing::next_from(&hear);
            if bytes.is_empty() {
                break;
            }
            seen.push_str(&String::from_utf8_lossy(&bytes));
        }
        assert!(seen.contains("USER=[] KEEP=[yes]"), "{seen}");
    }
}
