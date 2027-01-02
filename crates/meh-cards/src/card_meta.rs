use crate::{check, detect_image_mime};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_proto::{
    cards::Kind,
    content::{Data, File, Looks, MODEL},
};
use serde_json::Value;

pub const CARD: &str = "tools.meh/card";
pub const LARGEST_FILE: usize = 20 * 1024 * 1024;
const LARGEST_WORDS: usize = 2 * 1024 * 1024;
const LARGEST_PREVIEW: usize = 2 * 1024 * 1024;
const LONGEST_NAME: usize = 200;
const LONGEST_ADDRESS: usize = 2 * 1024;
const LONGEST_TYPE: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct CardMeta {
    pub name: String,
    pub file: Option<String>,
    pub preview: Option<String>,
    pub original: Option<Result<String, String>>,
}

fn can_be_seen(c: char) -> bool {
    let turns_text = matches!(
        c,
        '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    );
    !c.is_control() && !turns_text
}

fn is_plain(text: &str, longest: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= longest && text.chars().all(can_be_seen)
}

impl CardMeta {
    pub fn in_result(result: &Value) -> Option<Result<Self, String>> {
        result["_meta"].get(CARD).map(Self::read)
    }

    fn read(card: &Value) -> Result<Self, String> {
        let name = card["name"].as_str().ok_or("it has no name")?;
        if !is_plain(name, LONGEST_NAME) {
            return Err(format!(
                "its name has to be 1 to {LONGEST_NAME} ordinary characters"
            ));
        }
        let address = |which: &str| match &card[which] {
            Value::Null => Ok(None),
            Value::String(uri) if uri.len() <= LONGEST_ADDRESS && is_plain(uri, uri.len()) => {
                Ok(Some(uri.clone()))
            }
            _ => Err(format!("its {which} isn't a valid URL")),
        };
        Ok(Self {
            name: name.trim().to_owned(),
            file: address("file")?,
            preview: address("preview")?,
            original: address("original").transpose(),
        })
    }
}

struct Got {
    mime: String,
    data: Data,
    bytes: Vec<u8>,
}

impl Got {
    fn read(answer: &Value) -> Result<Self, String> {
        let one = &answer["contents"][0];
        let (data, bytes, usual) = match (one["text"].as_str(), one["blob"].as_str()) {
            (Some(text), _) => (
                Data::Text(text.to_owned()),
                text.as_bytes().to_vec(),
                "text/plain",
            ),
            (None, Some(blob)) => (
                Data::Base64(blob.to_owned()),
                STANDARD.decode(blob).map_err(|_| "isn't base64")?,
                "application/octet-stream",
            ),
            (None, None) => return Err("is empty".to_owned()),
        };
        let mime = one["mimeType"].as_str().unwrap_or(usual);
        if !is_plain(mime, LONGEST_TYPE) {
            return Err("has a type that can't be one".to_owned());
        }
        fits(&bytes, LARGEST_FILE)?;
        Ok(Self {
            mime: mime.to_owned(),
            data,
            bytes,
        })
    }

    fn file(self) -> File {
        File {
            mime: self.mime,
            data: self.data,
            looks: Looks::default(),
        }
    }

    fn picture(self) -> Result<File, String> {
        let mime = detect_image_mime(&self.bytes).ok_or("isn't a PNG, JPEG, WebP or GIF")?;
        Ok(File {
            mime: mime.to_owned(),
            data: Data::Base64(STANDARD.encode(&self.bytes)),
            looks: Looks::default(),
        })
    }
}

fn fits(bytes: &[u8], most: usize) -> Result<(), String> {
    match bytes.len() <= most {
        true => Ok(()),
        false => Err(format!("is larger than {} MB", most / 1024 / 1024)),
    }
}

pub fn file_for_a_page(answer: &Value) -> Result<File, String> {
    Ok(Got::read(answer)?.file())
}

pub fn original(answer: &Value) -> Result<File, String> {
    Ok(Got::read(answer)?.file())
}

pub fn preview(answer: &Value) -> Result<File, String> {
    let got = Got::read(answer)?;
    fits(&got.bytes, LARGEST_PREVIEW)?;
    got.picture()
}

pub fn file(uri: &str, answer: &Value) -> Result<File, String> {
    let got = Got::read(answer)?;
    match Kind::of_file(&got.mime, uri, got.data.is_words()) {
        Kind::Html => Err("is HTML. Name a page for it in the tool, as MCP Apps does".to_owned()),
        Kind::Picture => got.picture(),
        Kind::Model if got.data.is_words() => Err("is text, not a model".to_owned()),
        Kind::Model => {
            check(&got.bytes)?;
            Ok(File {
                mime: MODEL.to_owned(),
                ..got.file()
            })
        }
        Kind::Sound if got.data.is_words() => Err("is text, not a sound".to_owned()),
        Kind::Video if got.data.is_words() => Err("is text, not a video".to_owned()),
        Kind::Sound | Kind::Video | Kind::File => Ok(got.file()),
        Kind::App
        | Kind::Link
        | Kind::Prose
        | Kind::Mermaid
        | Kind::Table
        | Kind::Chart
        | Kind::Diff
        | Kind::Data
        | Kind::Code => {
            fits(&got.bytes, LARGEST_WORDS)?;
            let words = String::from_utf8(got.bytes).map_err(|_| "isn't text in UTF-8")?;
            Ok(File {
                mime: got.mime,
                data: Data::Text(words),
                looks: Looks::default(),
            })
        }
    }
}

#[cfg(test)]
mod tests;
