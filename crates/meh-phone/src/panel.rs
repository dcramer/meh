use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_client::{
    files::{self, Linked},
    link::Link,
};
use meh_link::{api::threads::LookInFolder, client::ClientError};
use meh_proto::{
    folder::{Entry, File, Found, Look},
    id::ThreadId,
    ui::{Icon, Row, View},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PanelAnswer {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
    #[serde(flatten)]
    pub picture: Option<Picture>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saves: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Picture {
    image: String,
    mime: &'static str,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct AtFile {
    pub file: String,
    pub line: Option<u32>,
    pub folder: bool,
}

#[derive(Deserialize)]
struct Change {
    path: String,
    added: u32,
    removed: u32,
}

pub async fn open(
    link: Link,
    thread: ThreadId,
    panel: String,
    at: Option<Value>,
) -> Result<PanelAnswer, ClientError> {
    match panel.as_str() {
        "changes" => changes(&link, thread, at).await,
        "files" => files(&link, thread, at).await,
        _ => Ok(PanelAnswer {
            title: panel,
            view: Some(View::Unknown),
            ..PanelAnswer::default()
        }),
    }
}

async fn look(link: &Link, thread: ThreadId, look: Look) -> Result<Value, ClientError> {
    let seen = link.ask(LookInFolder { thread, look }).await?;
    match seen.found {
        Found::Answer(value) => Ok(value),
        Found::Gone => Err(ClientError::GaveUp(
            "This thread's folder isn't on that device any more.".into(),
        )),
        Found::Failed(why) => Err(ClientError::GaveUp(why)),
    }
}

async fn changes(
    link: &Link,
    thread: ThreadId,
    at: Option<Value>,
) -> Result<PanelAnswer, ClientError> {
    let path = at
        .as_ref()
        .and_then(|it| it.get("change").and_then(Value::as_str))
        .filter(|path| !path.is_empty());
    if let Some(path) = path {
        let value = look(
            link,
            thread,
            Look::Diff {
                path: path.to_owned(),
            },
        )
        .await?;
        let text = value.as_str().unwrap_or_default().to_owned();
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        let subtitle = (name != path).then(|| path.to_owned());
        return Ok(PanelAnswer {
            title: name,
            subtitle,
            view: Some(View::Diff {
                path: path.to_owned(),
                text,
            }),
            ..PanelAnswer::default()
        });
    }
    let value = look(link, thread, Look::Changes).await?;
    let all: Vec<Change> = serde_json::from_value(value).unwrap_or_default();
    if all.is_empty() {
        return Ok(PanelAnswer {
            title: "Changes".into(),
            view: Some(View::nothing(
                "No changes yet",
                "Files the agent edits show up here.",
            )),
            ..PanelAnswer::default()
        });
    }
    let count = all.len();
    let rows = all
        .into_iter()
        .map(|change| Row {
            icon: Some(Icon::File),
            title: change.path.clone(),
            mono: true,
            counts: Some((change.added, change.removed)),
            open: Some(json!({"change": change.path})),
            ..Row::default()
        })
        .collect();
    let subtitle = if count == 1 {
        "1 file".into()
    } else {
        format!("{count} files")
    };
    Ok(PanelAnswer {
        title: "Changes".into(),
        subtitle: Some(subtitle),
        view: Some(View::Rows {
            rows,
            find: (count > 8).then(|| "Filter files".into()),
        }),
        ..PanelAnswer::default()
    })
}

async fn file(
    link: &Link,
    thread: ThreadId,
    path: String,
    line: Option<u32>,
) -> Result<PanelAnswer, ClientError> {
    let read = look(link, thread, Look::Read { path: path.clone() }).await?;
    let read: File = serde_json::from_value(read).unwrap_or(File::NotText(true));
    let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
    let answer = PanelAnswer {
        title: name.clone(),
        subtitle: (name != path).then(|| path.clone()),
        saves: Some(path.clone()),
        ..PanelAnswer::default()
    };
    if let File::Text(text) = read {
        let view = Some(View::Code {
            path,
            text,
            line,
            saves: true,
        });
        return Ok(PanelAnswer { view, ..answer });
    }
    let Some(mime) = files::picture(&path) else {
        let view = Some(View::nothing(name, "meh can't show this file."));
        return Ok(PanelAnswer { view, ..answer });
    };
    let (_, bytes) = files::whole(link, Linked { thread, path }).await?;
    let image = STANDARD.encode(bytes);
    let picture = Some(Picture { image, mime });
    Ok(PanelAnswer { picture, ..answer })
}

async fn files(
    link: &Link,
    thread: ThreadId,
    at: Option<Value>,
) -> Result<PanelAnswer, ClientError> {
    let at = at.and_then(|at| serde_json::from_value::<AtFile>(at).ok());
    let AtFile {
        file: path, line, ..
    } = at.unwrap_or_default();
    let parent = above(&path);
    let (list_result, changes_result) = tokio::join!(
        look(link, thread, Look::List { path: path.clone() }),
        look(link, thread, Look::Changes),
    );
    let list_value = list_result?;
    let entries: Option<Vec<Entry>> = serde_json::from_value(list_value).unwrap_or(None);
    let Some(mut entries) = entries else {
        return file(link, thread, path, line).await;
    };
    entries.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.cmp(&b.name)));
    let changed: Vec<String> = changes_result
        .ok()
        .and_then(|v| serde_json::from_value::<Vec<Change>>(v).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|c| c.path)
        .collect();
    let mut rows = Vec::with_capacity(entries.len() + 1);
    if !path.is_empty() {
        rows.push(Row {
            icon: Some(Icon::Folder),
            title: "..".into(),
            mono: true,
            open: Some(json!({"file": parent, "folder": true})),
            ..Row::default()
        });
    }
    for entry in entries {
        let its = inside(&path, &entry.name);
        let edited = changed.iter().any(|one| {
            if entry.folder {
                one.starts_with(&format!("{its}/"))
            } else {
                one == &its
            }
        });
        rows.push(Row {
            icon: Some(if entry.folder {
                Icon::Folder
            } else {
                Icon::File
            }),
            title: entry.name,
            mono: true,
            detail: if edited {
                "edited".into()
            } else {
                String::new()
            },
            open: Some(json!({"file": its, "folder": entry.folder})),
            ..Row::default()
        });
    }
    let find = (rows.len() > 8).then(|| "Filter files".into());
    Ok(PanelAnswer {
        title: if path.is_empty() {
            "Files".into()
        } else {
            path.rsplit('/').next().unwrap_or(&path).to_owned()
        },
        subtitle: (!path.is_empty()).then_some(path.clone()),
        view: Some(View::Rows { rows, find }),
        ..PanelAnswer::default()
    })
}

fn above(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((parent, _)) => parent.to_owned(),
        None => String::new(),
    }
}

fn inside(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_walk_up_and_down_cleanly() {
        assert_eq!(above("crates/mehd/src/lib.rs"), "crates/mehd/src");
        assert_eq!(above("Cargo.toml"), "");
        assert_eq!(above(""), "");
        assert_eq!(inside("", "Cargo.toml"), "Cargo.toml");
        assert_eq!(inside("ios/Meh", "Shell.swift"), "ios/Meh/Shell.swift");
    }
}
