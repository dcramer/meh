pub mod chrome;
mod page_shots;

use super::{in_picture, in_text};
use crate::{
    cli_error::{self, CliError},
    local_device::LocalDevice,
};
use chrome::{Drawn, Page};
use meh_proto::{
    content::{Block, Data, Looks},
    id::ThreadId,
};
pub use page_shots::{PageShots, page_shots};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ops::Not;

const CONVERSATION: u32 = 700;
const NARROWEST: u32 = 240;
const WIDEST: u32 = 1600;
const TALLEST_FRAME: u32 = 2000;
const MOST_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Show {
    html: Option<String>,
    file: Option<String>,
    title: Option<String>,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    html: Option<String>,
    file: Option<String>,
    width: Option<u32>,
    #[serde(default)]
    theme: Theme,
}

#[derive(Serialize)]
struct CheckReport<'a> {
    width: u32,
    height: u32,
    content_width: u32,
    pictured_height: u32,
    pictures: usize,
    #[serde(skip_serializing_if = "Not::not")]
    overflows_horizontally: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_frame_height: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hints: Vec<&'static str>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    console: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    script_result: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    script_error: Option<&'a str>,
}

async fn read_page(
    local_device: &LocalDevice,
    thread: ThreadId,
    html: Option<String>,
    file: Option<String>,
) -> cli_error::Result<String> {
    let html = match (html, file) {
        (Some(html), None) => html,
        (None, Some(file)) => {
            let read = local_device.read_file(thread, &file, MOST_BYTES).await?;
            let read = String::from_utf8(read.bytes).ok();
            read.ok_or_else(|| CliError::usage(format!("{file} isn't text")))?
        }
        _ => return Err(CliError::usage("give either html or file")),
    };
    if html.trim().is_empty() {
        return Err(CliError::usage("the page is empty"));
    }
    Ok(html)
}

pub async fn shown(
    local_device: &LocalDevice,
    thread: ThreadId,
    show: Show,
) -> cli_error::Result<(Block, Option<String>)> {
    let title = show
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_owned);
    let data = read_page(local_device, thread, show.html, show.file).await?;
    let block = Block::Resource {
        uri: format!("meh://shown/{}", title.as_deref().unwrap_or("untitled")),
        mime: "text/html".to_owned(),
        data: Data::Text(data),
        looks: Looks::default(),
        card: None,
    };
    Ok((block, title))
}

pub async fn check(
    local_device: &LocalDevice,
    thread: ThreadId,
    check: Check,
) -> cli_error::Result<Vec<Value>> {
    let width = check.width.unwrap_or(CONVERSATION);
    let page = Page {
        html: read_page(local_device, thread, check.html, check.file).await?,
        width: width.clamp(NARROWEST, WIDEST),
        is_dark: matches!(check.theme, Theme::Dark),
    };
    let drawn = page.draw().await?;
    let picture = |data: &String| in_picture("image/png", data);
    Ok([in_text(&about(&drawn))]
        .into_iter()
        .chain(drawn.pictures.iter().map(picture))
        .collect())
}

pub struct ArtifactBundleCheck {
    pub artifact_id: String,
    pub artifact_name: String,
    pub scope_kind: String,
    pub scope_id: String,
    pub version: u64,
    pub files: std::collections::BTreeMap<String, Vec<u8>>,
    pub state: Value,
    pub width: Option<u32>,
    pub is_dark: bool,
    pub is_mobile: Option<bool>,
    pub script: Option<String>,
}

pub async fn check_artifact_bundle(
    check: ArtifactBundleCheck,
) -> cli_error::Result<(String, Vec<String>)> {
    let width = check.width.unwrap_or(CONVERSATION).clamp(NARROWEST, WIDEST);
    let is_mobile = check.is_mobile.unwrap_or(width <= 500);
    let page = chrome::ArtifactBundlePage {
        artifact_id: check.artifact_id,
        artifact_name: check.artifact_name,
        scope_kind: check.scope_kind,
        scope_id: check.scope_id,
        version: check.version,
        files: check.files,
        state: check.state,
        width,
        is_dark: check.is_dark,
        is_mobile,
        script: check.script,
    };
    let drawn = page.draw().await?;
    Ok((about(&drawn), drawn.pictures))
}

fn about(drawn: &Drawn) -> String {
    let Drawn {
        width,
        height,
        content_width,
        pictured,
        ..
    } = *drawn;
    let mut hints = vec![];
    if drawn.said.iter().any(|said| said.contains("frame-src")) {
        hints.push(
            "A frame in it stays blank since external URLs are blocked; put its page in srcdoc.",
        );
    }
    serde_json::to_string(&CheckReport {
        width,
        height,
        content_width,
        pictured_height: pictured,
        pictures: drawn.pictures.len(),
        overflows_horizontally: content_width > width,
        max_frame_height: (height > TALLEST_FRAME).then_some(TALLEST_FRAME),
        hints,
        console: &drawn.said,
        script_result: drawn.script_result.as_ref(),
        script_error: drawn.script_error.as_deref(),
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn drawn(width: u32, height: u32) -> Drawn {
        Drawn {
            width,
            height,
            content_width: width,
            pictured: height,
            pictures: vec![String::new()],
            said: vec![],
            script_result: None,
            script_error: None,
        }
    }

    #[test]
    fn it_says_only_what_there_is_to_say() {
        let report: Value = serde_json::from_str(&about(&drawn(700, 320))).unwrap();
        assert_eq!(
            report,
            json!({
                "width": 700,
                "height": 320,
                "content_width": 700,
                "pictured_height": 320,
                "pictures": 1,
            })
        );
        let wrong = Drawn {
            content_width: 900,
            said: vec!["error: no such thing".to_owned()],
            ..drawn(700, 320)
        };
        let report: Value = serde_json::from_str(&about(&wrong)).unwrap();
        assert_eq!(report["overflows_horizontally"], true);
        assert_eq!(report["console"], json!(["error: no such thing"]));
        let framed = Drawn {
            said: vec!["error: it violates \"frame-src 'none'\"".to_owned()],
            ..drawn(700, 320)
        };
        let report: Value = serde_json::from_str(&about(&framed)).unwrap();
        assert!(report["hints"][0].as_str().unwrap().contains("srcdoc"));
    }

    #[test]
    fn it_says_when_a_page_is_taller_than_its_frame_or_its_pictures() {
        let tall = Drawn {
            pictured: 5600,
            ..drawn(700, 9000)
        };
        let report: Value = serde_json::from_str(&about(&tall)).unwrap();
        assert_eq!(report["max_frame_height"], 2000);
        assert_eq!(report["pictured_height"], 5600);
        assert_eq!(report["height"], 9000);
    }
}
