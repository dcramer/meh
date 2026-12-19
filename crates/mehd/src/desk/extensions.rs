use super::Desk;
use crate::{
    connectors,
    mcp::Start,
    screens::{Listening, SCREEN},
    words::say,
    worker::WorkerError,
};
use meh_proto::{
    extension::{Package, in_root, is_name, is_own, name_of},
    hlc::Stamp,
    id::ThreadId,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

const CODE: &str = "code";
const DATA: &str = "data";
const GONE: &str = "extensions-gone";
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub struct Ready {
    pub root: PathBuf,
    pub data: PathBuf,
    pub node: PathBuf,
}

impl Ready {
    pub fn fill(&self, start: &mut Start, screen: &Listening) {
        let root = self.root.to_string_lossy();
        start.command = in_root(&start.command, &root);
        start
            .args
            .iter_mut()
            .for_each(|arg| *arg = in_root(arg, &root));
        let its: [(&str, &Path); 3] = [
            ("PLUGIN_ROOT", &self.root),
            ("PLUGIN_DATA", &self.data),
            (SCREEN, &screen.at),
        ];
        let its = its.map(|(name, value)| (name.to_owned(), value.display().to_string()));
        start.environment.extend(its);
        if let Some(bin) = self.node.parent().filter(|bin| bin.is_absolute()) {
            let path = start.environment.remove("PATH");
            let path = path.or_else(|| std::env::var("PATH").ok());
            let path = format!("{}:{}", bin.display(), path.unwrap_or_default());
            start.environment.insert("PATH".to_owned(), path);
        }
    }
}

impl Desk {
    pub async fn get_ready(&self, thread: ThreadId, id: &str, mark: &str) -> Result<Ready, String> {
        let kept = self.state().extensions.remove(id);
        let kept = kept.and_then(|kept| kept.package());
        let kept = kept.filter(|package| package.mark() == mark);
        let package = kept.or_else(|| self.0.trials.package(thread, mark));
        let package = package.ok_or("that extension was replaced")?;
        let node = self.0.launcher.node().await?;
        let (all, name) = (self.home().extensions(), name_of(id));
        let root = all.join(CODE).join(name).join(mark);
        let data = all.join(DATA).join(thread.to_string()).join(name);
        let ready = Ready { root, data, node };
        let (root, data) = (ready.root.clone(), ready.data.clone());
        let unpacking = meh_telemetry::blocking(move || {
            fs::create_dir_all(data)?;
            unpack(&package, &root)
        });
        unpacking.await.map_err(say)?.map_err(say)?;
        Ok(ready)
    }

    pub(super) async fn forget_notes_of_removed(&self) -> Result<(), WorkerError> {
        let _only_one = self.0.forgetting.lock().await;
        let gone = self.state().extensions_gone;
        let known: BTreeMap<String, Stamp> = self.worker().setting(GONE)?;
        if gone == known {
            return Ok(());
        }
        let is_news = |by: &str| gone.get(by).is_some_and(|at| known.get(by) != Some(at));
        self.worker().forget_notes(is_news).await?;
        self.worker().set_setting(GONE, &gone)
    }

    pub(super) async fn tidy_extensions(&self) -> Result<(), WorkerError> {
        self.forget_trials_that_are_over()?;
        let Some(state) = self.heard_state() else {
            return Ok(());
        };
        let tried = self.0.trials.all_serving();
        let ids = tried.iter().filter_map(|serving| match &serving.source {
            connectors::Source::Extension { id, .. } => Some(&**id),
            _ => None,
        });
        let kept = state.extensions.keys().map(String::as_str);
        let kept: BTreeSet<_> = kept.chain(ids).map(|id| name_of(id).to_owned()).collect();
        let code = connectors::extensions(&state).into_iter().chain(tried);
        let code = code.filter_map(|serving| match serving.source {
            connectors::Source::Extension { id, mark } => {
                Some((name_of(&id).to_owned(), mark.to_string()))
            }
            _ => None,
        });
        let code: BTreeSet<_> = code.collect();
        let threads = self.worker().all()?.into_iter();
        let threads = threads.filter(|(_, (_, summary))| summary.archived_at_ms.is_none());
        let threads: BTreeSet<_> = threads.map(|(thread, _)| thread.to_string()).collect();
        let all = self.home().extensions();
        let tidying = meh_telemetry::blocking(move || {
            keep_only(&all.join(CODE), |name, mark| {
                code.contains(&(name.to_owned(), mark.to_owned()))
            })?;
            keep_only(&all.join(DATA), |thread, name| {
                threads.contains(thread) && kept.contains(name)
            })
        });
        Ok(tidying.await??)
    }
}

pub fn has_a_fine_name(id: &str) -> bool {
    is_own(id) && is_name(name_of(id))
}

fn unpack(package: &Package, root: &Path) -> io::Result<()> {
    let _only_one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    if root.is_dir() {
        return Ok(());
    }
    let program = package.program().map_err(io::Error::other)?;
    let partial = root.with_extension("partial");
    let _ = fs::remove_dir_all(&partial);
    for file in program.iter().flat_map(|program| program.files()) {
        let to = partial.join(file);
        fs::create_dir_all(to.parent().unwrap_or(&partial))?;
        fs::write(to, &*package.files[file])?;
    }
    fs::create_dir_all(&partial)?;
    match fs::rename(&partial, root) {
        Err(_) if root.is_dir() => Ok(()),
        done => done,
    }
}

fn keep_only(folder: &Path, stays: impl Fn(&str, &str) -> bool) -> io::Result<()> {
    let _only_one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let within = |folder: &Path| -> io::Result<Vec<(String, PathBuf)>> {
        match fs::read_dir(folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(vec![]),
            entries => entries?
                .map(|entry| {
                    let entry = entry?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    Ok((name, entry.path()))
                })
                .collect(),
        }
    };
    for (outer, folder) in within(folder)? {
        let (stay, go): (Vec<_>, Vec<_>) = within(&folder)?
            .into_iter()
            .partition(|(inner, _)| stays(&outer, inner));
        for (_, path) in go {
            fs::remove_dir_all(path)?;
        }
        if stay.is_empty() {
            fs::remove_dir(folder)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder() -> PathBuf {
        std::env::temp_dir().join(format!("meh-extensions-{:x}", rand::random::<u64>()))
    }

    #[test]
    fn only_the_files_it_names_are_written() {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/a/server.mjs"]});
        let servers = json!({"mcpServers": {"toy": server}}).to_string();
        let package = Package {
            files: [
                ("mcp.json".to_owned(), servers.into()),
                ("a/server.mjs".to_owned(), "1".into()),
                ("../../elsewhere".to_owned(), "2".into()),
            ]
            .into(),
            ..Package::new("{}", "")
        };
        let all = folder();
        let root = all.join("toy/0f");
        unpack(&package, &root).unwrap();
        unpack(&package, &root).unwrap();
        assert_eq!(fs::read_to_string(root.join("a/server.mjs")).unwrap(), "1");
        assert!(!all.join("elsewhere").exists());
        assert_eq!(fs::read_dir(all.join("toy")).unwrap().count(), 1);
        fs::remove_dir_all(all).unwrap();
    }

    #[test]
    fn several_threads_can_start_it_at_once() {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/server.mjs"]});
        let servers = json!({"mcpServers": {"toy": server}}).to_string();
        let package = Package {
            files: [
                ("mcp.json".to_owned(), servers.into()),
                ("server.mjs".to_owned(), "1".repeat(1 << 16).into()),
            ]
            .into(),
            ..Package::new("{}", "")
        };
        let all = folder();
        for mark in 0..50 {
            let root = all.join(format!("toy/{mark}"));
            let together = std::sync::Barrier::new(8);
            std::thread::scope(|scope| {
                let start = || {
                    together.wait();
                    unpack(&package, &root)
                };
                let starts = [(); 8].map(|()| scope.spawn(start));
                for start in starts {
                    start.join().unwrap().unwrap();
                }
            });
            let its = fs::read_to_string(root.join("server.mjs")).unwrap();
            assert_eq!(its.len(), 1 << 16);
        }
        fs::remove_dir_all(all).unwrap();
    }

    #[test]
    fn what_nobody_uses_any_more_goes() {
        let all = folder();
        for path in ["toy/new", "toy/old", "gone/new"] {
            fs::create_dir_all(all.join(path)).unwrap();
        }
        let keep = || keep_only(&all, |name, mark| (name, mark) == ("toy", "new"));
        keep().unwrap();
        keep().unwrap();
        assert!(all.join("toy/new").is_dir() && !all.join("toy/old").exists());
        assert!(!all.join("gone").exists());
        fs::remove_dir_all(&all).unwrap();
        keep().unwrap();
    }
}
