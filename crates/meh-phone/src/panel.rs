use meh_client::link::Link;
use meh_link::{api::threads::LookInFolder, client::ClientError};
use meh_proto::{
    folder::{Entry, File, Found, Look, Place},
    id::ThreadId,
    ui::{Icon, Row, View},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PanelAnswer {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<Value>,
    pub view: View,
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
            subtitle: None,
            up: None,
            view: View::Unknown,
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
            up: Some(Value::Null),
            view: View::Diff {
                path: path.to_owned(),
                text,
            },
        });
    }
    let value = look(link, thread, Look::Changes).await?;
    let all: Vec<Change> = serde_json::from_value(value).unwrap_or_default();
    if all.is_empty() {
        return Ok(PanelAnswer {
            title: "Changes".into(),
            subtitle: None,
            up: None,
            view: View::Nothing {
                title: "No changes yet".into(),
                text: "Files the agent edits show up here.".into(),
            },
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
        up: None,
        view: View::Rows {
            rows,
            find: (count > 8).then(|| "Filter files".into()),
        },
    })
}

async fn files(
    link: &Link,
    thread: ThreadId,
    at: Option<Value>,
) -> Result<PanelAnswer, ClientError> {
    let (path, line) = resolve_file(link, thread, at).await?;
    let parent = above(&path);
    let list_value = look(link, thread, Look::List { path: path.clone() }).await?;
    let entries: Option<Vec<Entry>> = serde_json::from_value(list_value).unwrap_or(None);
    let Some(mut entries) = entries else {
        let file_value = look(link, thread, Look::Read { path: path.clone() }).await?;
        let file: File = serde_json::from_value(file_value).unwrap_or(File::NotText(true));
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        let subtitle = (name != path).then(|| path.clone());
        let view = match file {
            File::Text(text) => View::Code { path, text, line },
            File::TooBig(_) => View::Nothing {
                title: name.clone(),
                text: "Too big to show here.".into(),
            },
            File::NotText(_) => View::Nothing {
                title: name.clone(),
                text: "Not a text file.".into(),
            },
        };
        return Ok(PanelAnswer {
            title: name,
            subtitle,
            up: Some(json!({"file": parent})),
            view,
        });
    };
    entries.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.cmp(&b.name)));
    let changed: Vec<String> = look(link, thread, Look::Changes)
        .await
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
            open: Some(json!({"file": parent})),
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
            open: Some(json!({"file": its})),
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
        up: (!path.is_empty()).then(|| json!({"file": parent})),
        view: View::Rows { rows, find },
    })
}

async fn resolve_file(
    link: &Link,
    thread: ThreadId,
    at: Option<Value>,
) -> Result<(String, Option<u32>), ClientError> {
    if let Some(link_str) = at
        .as_ref()
        .and_then(|it| it.get("link").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
    {
        if let Ok(found) = look(
            link,
            thread,
            Look::Find {
                link: link_str.to_owned(),
            },
        )
        .await
            && let Ok(Some(place)) = serde_json::from_value::<Option<Place>>(found)
        {
            return Ok((place.path, place.line));
        }
        return Ok((link_str.to_owned(), None));
    }
    let path = at
        .as_ref()
        .and_then(|it| it.get("file").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();
    let line = at
        .as_ref()
        .and_then(|it| it.get("line").and_then(Value::as_u64))
        .and_then(|n| u32::try_from(n).ok());
    Ok((path, line))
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
