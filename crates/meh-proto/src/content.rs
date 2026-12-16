//! One content model for messages, tool results and attachments (TC1).
//!
//! The kinds are MCP's, used even for agents that don't speak MCP.

use crate::id::BlobId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Bytes either travel with the event or stay on the worker until shown (TC5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Data {
    Text(String),
    Base64(String),
    Blob {
        id: BlobId,
        bytes: u64,
        /// It was [`Data::Text`].
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        text: bool,
    },
}

/// Anything bigger than this is stored as a blob rather than sent in the stream. Every
/// app that opens the thread would get all of it, each time.
pub const INLINE_LIMIT: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    /// From the start of a PNG, JPEG, GIF or WebP file. `None` for anything else.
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
                b"VP8X" => size(three(24)? + 1, three(27)? + 1),
                _ => None,
            };
        }
        if !bytes.starts_with(&[0xFF, 0xD8]) {
            return None;
        }
        let mut at = 2;
        loop {
            // Any number of these can come before a marker.
            while *bytes.get(at)? == 0xFF && *bytes.get(at + 1)? == 0xFF {
                at += 1;
            }
            let (start, marker) = (*bytes.get(at)?, *bytes.get(at + 1)?);
            if start != 0xFF {
                return None;
            }
            // The frame itself. These three in the same range are something else.
            if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                return size(big(at + 7)?.into(), big(at + 5)?.into());
            }
            at += 2 + usize::from(big(at + 2)?);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
        /// In pixels, so that its place is known before it's loaded (TR12).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Size>,
    },
    Audio {
        mime: String,
        data: Data,
    },
    ResourceLink {
        uri: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
    },
    Resource {
        uri: String,
        mime: String,
        data: Data,
    },
    Structured {
        value: Value,
    },
    /// An MCP App. `server` is shown as "App from <server>" (V10).
    App {
        server: String,
        uri: String,
        html: Data,
        /// Network domains the server declared. Empty means no network (IA5).
        #[serde(default)]
        domains: Vec<String>,
        input: Value,
        result: Value,
    },
}

impl Block {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    /// Read one item of an MCP result. `None` for kinds we don't know, which
    /// callers skip rather than fail on.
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
                size: None,
            },
            "audio" => Self::Audio {
                mime: mime(item)?,
                data: Data::Base64(str(item, "data")?),
            },
            "resource_link" => Self::ResourceLink {
                uri: str(item, "uri")?,
                name: str(item, "name")?,
                mime: mime(item),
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
                }
            }
            _ => return None,
        })
    }

    /// Worth showing on its own instead of folding away with its step (TC2).
    pub fn stands_alone(&self) -> bool {
        !matches!(self, Self::Text { .. } | Self::Structured { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        // An EXIF part comes first, as from a phone.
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
}
