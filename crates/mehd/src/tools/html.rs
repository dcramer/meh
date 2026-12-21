mod chrome;

use crate::{
    desk::Desk,
    problem::{self, Problem},
};
use chrome::{Drawn, Page};
use meh_proto::{
    content::{Block, Data},
    id::ThreadId,
};
use serde::Deserialize;
use serde_json::{Value, json};

const CONVERSATION: u32 = 700;
const NARROWEST: u32 = 240;
const WIDEST: u32 = 1600;
const TALLEST_FRAME: u32 = 2000;

#[derive(Deserialize)]
pub struct Written {
    html: Option<String>,
    file: Option<String>,
}

#[derive(Deserialize)]
pub struct Show {
    #[serde(flatten)]
    page: Written,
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
pub struct Check {
    #[serde(flatten)]
    page: Written,
    width: Option<u32>,
    #[serde(default)]
    theme: Theme,
}

impl Written {
    fn read(self, desk: &Desk, thread: ThreadId) -> problem::Result<String> {
        let html = match (self.html, self.file) {
            (Some(html), None) => html,
            (None, Some(file)) => {
                let found = desk.find_files(thread, std::slice::from_ref(&file))?;
                let read = found
                    .first()
                    .map(|found| std::fs::read_to_string(&found.path));
                let read = read.and_then(Result::ok);
                read.ok_or_else(|| Problem::usage(format!("{file} isn't text")))?
            }
            _ => return Err(Problem::usage("give either html or file")),
        };
        if html.trim().is_empty() {
            return Err(Problem::usage("the page is empty"));
        }
        Ok(html)
    }
}

pub fn shown(desk: &Desk, thread: ThreadId, show: Show) -> problem::Result<Block> {
    let title = show.title.filter(|title| !title.is_empty());
    Ok(Block::Resource {
        uri: format!("meh://shown/{}", title.as_deref().unwrap_or("untitled")),
        mime: "text/html".to_owned(),
        data: Data::Text(show.page.read(desk, thread)?),
    })
}

pub async fn check(desk: &Desk, thread: ThreadId, check: Check) -> problem::Result<Vec<Value>> {
    let width = check.width.unwrap_or(CONVERSATION);
    let page = Page {
        html: check.page.read(desk, thread)?,
        width: width.clamp(NARROWEST, WIDEST),
        is_dark: matches!(check.theme, Theme::Dark),
    };
    let drawn = page.draw().await?;
    let text = json!({"type": "text", "text": about(&drawn)});
    let picture = |data: &String| json!({"type": "image", "mimeType": "image/png", "data": data});
    Ok([text]
        .into_iter()
        .chain(drawn.pictures.iter().map(picture))
        .collect())
}

fn about(drawn: &Drawn) -> String {
    let Drawn {
        width,
        height,
        content_width,
        ..
    } = *drawn;
    let mut lines = vec![format!("{width}px wide and {height}px tall.")];
    if content_width > width {
        lines.push(format!(
            "What's in it is {content_width}px wide, so it scrolls sideways."
        ));
    }
    if height > TALLEST_FRAME {
        lines.push(format!(
            "In the conversation it's {TALLEST_FRAME}px tall at most, and scrolls."
        ));
    }
    if drawn.pictured < height {
        lines.push(format!("The pictures end at {}px.", drawn.pictured));
    } else if drawn.pictures.len() > 1 {
        lines.push("The pictures go from top to bottom.".to_owned());
    }
    if !drawn.said.is_empty() {
        lines.push("It said:".to_owned());
        lines.extend(drawn.said.iter().map(|said| format!("- {said}")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(width: u32, height: u32) -> Drawn {
        Drawn {
            width,
            height,
            content_width: width,
            pictured: height,
            pictures: vec![String::new()],
            said: vec![],
        }
    }

    #[test]
    fn it_says_only_what_there_is_to_say() {
        assert_eq!(about(&drawn(700, 320)), "700px wide and 320px tall.");
        let wrong = Drawn {
            content_width: 900,
            said: vec!["error: no such thing".to_owned()],
            ..drawn(700, 320)
        };
        assert_eq!(
            about(&wrong),
            "700px wide and 320px tall.\nWhat's in it is 900px wide, so it scrolls sideways.\n\
             It said:\n- error: no such thing"
        );
    }

    #[test]
    fn it_says_when_a_page_is_taller_than_its_frame_or_its_pictures() {
        let tall = Drawn {
            pictured: 5600,
            ..drawn(700, 9000)
        };
        let about = about(&tall);
        assert!(about.contains("2000px tall at most"), "{about}");
        assert!(about.contains("end at 5600px"), "{about}");
    }
}
