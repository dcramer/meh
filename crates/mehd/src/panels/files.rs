use super::{Context, Panel, show};
use crate::words::say;
use crate::{adapter::Reply, worktree};
use meh_link::answer::Failure;
use meh_proto::ui::{Glance, Icon, Row, Shown, Tab, View};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Component, Path},
};

pub struct Files;

const LARGEST: u64 = 512 * 1024;

impl Panel for Files {
    fn id(&self) -> &'static str {
        "files"
    }

    fn name(&self) -> &'static str {
        "Files"
    }

    fn icon(&self) -> &'static str {
        "folder"
    }

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        let local = context.desk.worker().local(context.thread);
        let is_here = local.is_ok_and(|local| !local.removed);
        Some(Tab {
            glance: is_here.then(|| Glance::new("", "Everything in its folder")),
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            let local = context.desk.worker().local(context.thread).map_err(say)?;
            if local.removed {
                let (title, text) = (
                    "No folder",
                    "It's been cleaned up. Send a message to bring it back.",
                );
                return Ok(show(View::Nothing {
                    title: title.into(),
                    text: text.into(),
                }));
            }
            let path = action["path"].as_str().unwrap_or_default().to_owned();
            let work = move || open(&local.worktree, &path);
            meh_telemetry::blocking(work).await.map_err(say)?.map(show)
        })
    }
}

fn open(tree: &worktree::Worktree, path: &str) -> Result<View, Failure> {
    let relative = Path::new(path);
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err("that's outside this thread's folder".into());
    }
    let full = tree.path.join(relative);
    let real = full.canonicalize().map_err(say)?;
    if !real.starts_with(tree.path.canonicalize().map_err(say)?) {
        return Err("that's outside this thread's folder".into());
    }
    if real.is_file() {
        if real.metadata().map_err(say)?.len() > LARGEST {
            let (title, text) = (path.to_owned(), "Too big to show here.".to_owned());
            return Ok(View::Nothing { title, text });
        }
        let bytes = std::fs::read(real).map_err(say)?;
        return Ok(match String::from_utf8(bytes) {
            Ok(text) => View::Code {
                path: path.to_owned(),
                text,
            },
            Err(_) => View::Nothing {
                title: path.to_owned(),
                text: "Not a text file.".to_owned(),
            },
        });
    }
    let changed: BTreeSet<_> = worktree::changes(tree)
        .map_err(say)?
        .into_iter()
        .map(|file| file.path)
        .collect();
    let mut entries: Vec<_> = std::fs::read_dir(real)
        .map_err(say)?
        .flatten()
        .filter(|entry| entry.file_name() != ".git")
        .map(|entry| {
            (
                !entry.path().is_dir(),
                entry.file_name().to_string_lossy().into_owned(),
            )
        })
        .collect();
    entries.sort();
    let up = relative.parent().map(|parent| Row {
        icon: Some(Icon::Folder),
        title: "..".to_owned(),
        mono: true,
        open: Some(json!({"path": parent})),
        ..Row::default()
    });
    let rows = entries.into_iter().map(|(is_file, name)| {
        let path = relative.join(&name).to_string_lossy().into_owned();
        let edited = if is_file {
            changed.contains(&path)
        } else {
            changed
                .iter()
                .any(|file| file.starts_with(&format!("{path}/")))
        };
        Row {
            icon: Some(if is_file { Icon::File } else { Icon::Folder }),
            title: name,
            mono: true,
            detail: if edited { "edited" } else { "" }.to_owned(),
            open: Some(json!({"path": path})),
            ..Row::default()
        }
    });
    Ok(View::Rows {
        rows: up.into_iter().chain(rows).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_outside_the_folder_can_be_opened() {
        let dir = std::env::temp_dir().join(format!("meh-files-{}", rand::random::<u64>()));
        std::fs::create_dir_all(dir.join("tree")).unwrap();
        std::fs::write(dir.join("secret"), "s").unwrap();
        std::fs::write(dir.join("tree/ok.txt"), "fine").unwrap();
        std::os::unix::fs::symlink(dir.join("secret"), dir.join("tree/link")).unwrap();
        let tree = worktree::Worktree {
            path: dir.join("tree"),
            ..Default::default()
        };
        assert!(matches!(open(&tree, "ok.txt"), Ok(View::Code { text, .. }) if text == "fine"));
        for path in ["../secret", "/etc/passwd", "link", "ok.txt/../../secret"] {
            assert!(open(&tree, path).is_err(), "{path}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
