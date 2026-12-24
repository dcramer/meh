pub mod frame;

use crate::id::BlobId;
use frame::Hosts;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Data {
    Text(String),
    Base64(String),
    Blob {
        id: BlobId,
        bytes: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        text: bool,
    },
}

pub const MODEL: &str = "model/gltf-binary";
const PICTURES: &str = "image/";
pub const INLINE_LIMIT: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub fn of_image(bytes: &[u8]) -> Option<Self> {
        let big = |at: usize| Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        let little = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        let size =
            |width: u32, height: u32| (width > 0 && height > 0).then_some(Self { width, height });
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            let word =
                |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
            return size(word(16)?, word(20)?);
        }
        if bytes.starts_with(b"GIF8") {
            return size(little(6)?.into(), little(8)?.into());
        }
        if bytes.starts_with(b"RIFF") && bytes.get(8..12)? == b"WEBP" {
            let three = |at: usize| {
                let bytes = bytes.get(at..at + 3)?;
                Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]))
            };
            return match bytes.get(12..16)? {
                b"VP8 " => size((little(26)? & 0x3FFF).into(), (little(28)? & 0x3FFF).into()),
                b"VP8L" => {
                    let bits = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
                    size((bits & 0x3FFF) + 1, (bits >> 14 & 0x3FFF) + 1)
                }
                b"VP8X" => {
                    let size = size(three(24)? + 1, three(27)? + 1)?;
                    Some(size.as_seen(exif_of_webp(bytes)))
                }
                _ => None,
            };
        }
        if !bytes.starts_with(&[0xFF, 0xD8]) {
            return None;
        }
        let (mut at, mut exif) = (2, None);
        loop {
            while *bytes.get(at)? == 0xFF && *bytes.get(at + 1)? == 0xFF {
                at += 1;
            }
            let (start, marker) = (*bytes.get(at)?, *bytes.get(at + 1)?);
            if start != 0xFF {
                return None;
            }
            if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                let size = size(big(at + 7)?.into(), big(at + 5)?.into())?;
                return Some(size.as_seen(exif));
            }
            let end = at + 2 + usize::from(big(at + 2)?);
            if marker == 0xE1 {
                let its = bytes.get(at + 4..end);
                exif = exif.or(its.and_then(|its| its.strip_prefix(b"Exif\0\0")));
            }
            at = end;
        }
    }

    fn as_seen(self, exif: Option<&[u8]>) -> Self {
        match exif.is_some_and(|exif| lies_on_its_side(exif).unwrap_or(false)) {
            true => Self {
                width: self.height,
                height: self.width,
            },
            false => self,
        }
    }
}

fn exif_of_webp(bytes: &[u8]) -> Option<&[u8]> {
    let mut at = 12;
    loop {
        let length = u32::from_le_bytes(bytes.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let its = at + 8..(at + 8).checked_add(length)?;
        if bytes.get(at..at + 4)? == b"EXIF" {
            return bytes.get(its);
        }
        at = its.end.checked_add(length % 2)?;
    }
}

fn lies_on_its_side(exif: &[u8]) -> Option<bool> {
    const ORIENTATION: u16 = 0x0112;
    let is_little = match exif.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let bytes = exif.get(at..at + 2)?.try_into().ok()?;
        Some(match is_little {
            true => u16::from_le_bytes(bytes),
            false => u16::from_be_bytes(bytes),
        })
    };
    let first: [u8; 4] = exif.get(4..8)?.try_into().ok()?;
    let first = match is_little {
        true => u32::from_le_bytes(first),
        false => u32::from_be_bytes(first),
    } as usize;
    let first = first.min(exif.len());
    let entries = (0..usize::from(short(first)?)).map(|i| first + 2 + 12 * i);
    let mut found = entries.filter(|at| short(*at) == Some(ORIENTATION));
    Some((5..=8).contains(&short(found.next()? + 8)?))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Looks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub size: Option<Size>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub thumbhash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub mark: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    Image {
        mime: String,
        data: Data,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(flatten)]
        looks: Looks,
    },
    Audio {
        mime: String,
        data: Data,
        #[serde(flatten)]
        looks: Looks,
    },
    ResourceLink {
        uri: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, type = "number"))]
        bytes: Option<u64>,
    },
    Resource {
        uri: String,
        mime: String,
        data: Data,
        #[serde(flatten)]
        looks: Looks,
    },
    Structured {
        #[cfg_attr(feature = "typescript", ts(type = "unknown"))]
        value: Value,
    },
    App {
        server: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leads: Option<String>,
        uri: String,
        html: Data,
        #[serde(default)]
        domains: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        hosts: Option<Hosts>,
        #[cfg_attr(feature = "typescript", ts(type = "unknown"))]
        input: Value,
        #[cfg_attr(feature = "typescript", ts(type = "unknown"))]
        result: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        given: Option<Box<Data>>,
    },
}

pub fn is_picture(mime: &str) -> bool {
    mime.starts_with(PICTURES)
}

pub fn has_preview(mime: &str) -> bool {
    is_picture(mime) || mime == MODEL
}

pub fn words(content: &[Block]) -> String {
    let text = |block: &Block| match block {
        Block::Text { text } => Some(text.trim().to_owned()),
        _ => None,
    };
    let all: Vec<_> = content.iter().filter_map(text).collect();
    all.join("\n\n").trim().to_owned()
}

pub fn reworded(content: &[Block], text: &str) -> Vec<Block> {
    let is_text = |block: &&Block| matches!(block, Block::Text { .. });
    let others = content.iter().filter(|block| !is_text(block)).cloned();
    let text = Some(text.trim()).filter(|text| !text.is_empty());
    others.chain(text.map(Block::text)).collect()
}

impl Block {
    pub fn name(&self) -> String {
        let last = |uri: &str| {
            let path = uri
                .split(['?', '#'])
                .next()
                .unwrap_or_default()
                .trim_end_matches('/');
            decode(path.rsplit('/').next().unwrap_or(path))
        };
        match self {
            Block::Image { name, .. } => name.clone().unwrap_or_else(|| "Image".into()),
            Block::Audio { .. } => "Audio".into(),
            Block::Resource { uri, .. } => last(uri),
            Block::ResourceLink { name, uri, .. } => {
                if name.is_empty() {
                    last(uri)
                } else {
                    name.clone()
                }
            }
            Block::App { uri, .. } => {
                let name = last(uri).trim_end_matches(".html").replace(['-', '_'], " ");
                let mut letters = name.chars();
                letters
                    .next()
                    .map(|first| first.to_uppercase().chain(letters).collect())
                    .unwrap_or_default()
            }
            Block::Structured { .. } => "Data".into(),
            Block::Text { .. } => "Text".into(),
        }
    }

    pub fn data_mut(&mut self) -> impl Iterator<Item = (&str, &mut Data)> {
        let both = match self {
            Self::Image { mime, data, .. }
            | Self::Audio { mime, data, .. }
            | Self::Resource { mime, data, .. } => [Some((mime.as_str(), data)), None],
            Self::App { html, given, .. } => [
                Some(("text/html", html)),
                given
                    .as_deref_mut()
                    .map(|given| ("application/json", given)),
            ],
            Self::Text { .. } | Self::ResourceLink { .. } | Self::Structured { .. } => [None, None],
        };
        both.into_iter().flatten()
    }

    pub fn media_mut(&mut self) -> Option<(&str, &mut Data, &mut Looks)> {
        match self {
            Self::Image {
                mime, data, looks, ..
            }
            | Self::Audio { mime, data, looks }
            | Self::Resource {
                mime, data, looks, ..
            } => Some((mime, data, looks)),
            _ => None,
        }
    }

    pub fn media(&self) -> Option<(&str, &Data, &Looks)> {
        match self {
            Self::Image {
                mime, data, looks, ..
            }
            | Self::Audio { mime, data, looks }
            | Self::Resource {
                mime, data, looks, ..
            } => Some((mime, data, looks)),
            _ => None,
        }
    }

    pub fn gives_apart(&mut self) {
        if let Self::App {
            input,
            result,
            given: given @ None,
            ..
        } = self
        {
            let both = json!({"input": input, "result": result}).to_string();
            if both.len() > INLINE_LIMIT {
                (*input, *result) = (Value::Null, Value::Null);
                *given = Some(Data::Text(both).into());
            }
        }
    }

    pub fn gives_again(&mut self) {
        if let Self::App {
            input,
            result,
            given,
            ..
        } = self
            && let Some(Data::Text(both)) = given.as_deref()
            && let Ok(mut both) = serde_json::from_str::<Value>(both)
        {
            (*input, *result) = (both["input"].take(), both["result"].take());
            *given = None;
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn from_mcp(item: &Value) -> Option<Self> {
        let str = |value: &Value, key: &str| value.get(key)?.as_str().map(str::to_owned);
        let mime = |value: &Value| str(value, "mimeType");
        Some(match item.get("type")?.as_str()? {
            "text" => Self::Text {
                text: str(item, "text")?,
            },
            "image" => Self::Image {
                mime: mime(item)?,
                data: Data::Base64(str(item, "data")?),
                name: None,
                looks: Looks::default(),
            },
            "audio" => Self::Audio {
                mime: mime(item)?,
                data: Data::Base64(str(item, "data")?),
                looks: Looks::default(),
            },
            "resource_link" => Self::ResourceLink {
                uri: str(item, "uri")?,
                name: str(item, "name")?,
                mime: mime(item),
                bytes: item["size"].as_u64(),
            },
            "resource" => {
                let resource = item.get("resource")?;
                let data = str(resource, "text")
                    .map(Data::Text)
                    .or_else(|| str(resource, "blob").map(Data::Base64))?;
                let mime = mime(resource).unwrap_or_else(|| "text/plain".to_owned());
                Self::Resource {
                    uri: str(resource, "uri")?,
                    mime,
                    data,
                    looks: Looks::default(),
                }
            }
            _ => return None,
        })
    }

    pub fn stands_alone(&self) -> bool {
        !matches!(self, Self::Text { .. } | Self::Structured { .. })
    }
}

fn decode(text: &str) -> String {
    let mut bytes = vec![];
    let mut rest = text.as_bytes();
    while let [first, more @ ..] = rest {
        let hex = more.get(..2).and_then(|hex| std::str::from_utf8(hex).ok());
        match hex
            .filter(|_| *first == b'%')
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            Some(byte) => {
                bytes.push(byte);
                rest = &more[2..];
            }
            None => {
                bytes.push(*first);
                rest = more;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn new_words_leave_what_is_attached() {
        let picture = || Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: None,
            looks: Looks::default(),
        };
        let before = [Block::text("Look"), picture(), Block::text(" here ")];
        assert_eq!(words(&before), "Look\n\nhere");
        let now = vec![picture(), Block::text("There")];
        assert_eq!(reworded(&before, " There "), now);
        assert_eq!(reworded(&before, " "), [picture()]);
        assert_eq!(words(&[picture()]), "");
    }

    #[test]
    fn reads_mcp_results_and_skips_what_it_does_not_know() {
        let items = [
            json!({"type": "text", "text": "hi"}),
            json!({"type": "image", "data": "aGk=", "mimeType": "image/png"}),
            json!({"type": "resource", "resource": {"uri": "file:///a", "text": "x"}}),
            json!({"type": "hologram"}),
            json!({"type": "image", "data": "no type"}),
        ];
        let blocks: Vec<_> = items.iter().filter_map(Block::from_mcp).collect();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0], Block::text("hi"));
        assert_eq!(
            blocks.iter().map(Block::stands_alone).collect::<Vec<_>>(),
            [false, true, true]
        );
    }

    #[test]
    fn reads_an_images_size_from_its_first_bytes() {
        let size = |width, height| Some(Size { width, height });
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x05\0\0\0\x03\x20";
        assert_eq!(Size::of_image(png), size(1280, 800));
        assert_eq!(Size::of_image(b"GIF89a\x40\x01\xf0\0"), size(320, 240));
        let jpeg = b"\xff\xd8\xff\xe1\0\x04ab\xff\xff\xc0\0\x11\x08\x02\x58\x03\x20";
        assert_eq!(Size::of_image(jpeg), size(800, 600));
        let webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x7f\x02\0\xdf\x01\0";
        assert_eq!(Size::of_image(webp), size(640, 480));
        for bad in [
            &b""[..],
            b"\x89PNG\r\n\x1a\n",
            b"\xff\xd8\xff",
            b"<svg/>",
            &png[..20],
        ] {
            assert_eq!(Size::of_image(bad), None);
        }
    }

    #[test]
    fn blocks_are_called_what_their_cards_call_them() {
        let resource = |uri: &str| Block::Resource {
            uri: uri.into(),
            mime: "text/plain".into(),
            data: Data::Text(String::new()),
            looks: Looks::default(),
        };
        assert_eq!(resource("file:///work/sales.csv").name(), "sales.csv");
        assert_eq!(
            resource("chart:///Loaves%20sold%20(made-up)").name(),
            "Loaves sold (made-up)"
        );
        assert_eq!(resource("file:///100%").name(), "100%");
        assert_eq!(resource("file:///%ff").name(), "%ff");
        let app = Block::App {
            server: "board".into(),
            leads: None,
            uri: "ui://board/task-list.html".into(),
            html: Data::Text(String::new()),
            domains: vec![],
            hosts: None,
            input: serde_json::Value::Null,
            result: serde_json::Value::Null,
            given: None,
        };
        assert_eq!(app.name(), "Task list");
    }
}
