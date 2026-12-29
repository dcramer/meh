use super::endpoint::{Passed, endpoint};
use meh_proto::id::{BlobId, ParcelId, ThreadId};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};

pub const ABOUT: &str = "meh-file";
pub const ENCLOSED: &str = "/link/files";
pub const UNKNOWN_KIND: &str = "application/octet-stream";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum VideoSource {
    Linked { link: String },
    Attached { blob: BlobId },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoPart {
    Info,
    Poster,
    Master,
    Playlist { rung: String },
    Init { rung: String },
    Segment { rung: String, index: u32 },
}

impl VideoPart {
    pub fn parse(part: &str) -> Option<Self> {
        match part {
            "info.json" => Some(Self::Info),
            "poster.jpg" => Some(Self::Poster),
            "master.m3u8" => Some(Self::Master),
            _ => {
                let rest = part.strip_prefix("v/")?;
                let (rung, file) = rest.split_once('/')?;
                let valid_rung = !rung.is_empty()
                    && rung.len() <= 16
                    && rung
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
                if !valid_rung {
                    return None;
                }
                match file {
                    "index.m3u8" => Some(Self::Playlist {
                        rung: rung.to_owned(),
                    }),
                    "init.mp4" => Some(Self::Init {
                        rung: rung.to_owned(),
                    }),
                    _ => {
                        let digits = file.strip_prefix("seg-")?.strip_suffix(".m4s")?;
                        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                            return None;
                        }
                        if digits.len() > 1 && digits.starts_with('0') {
                            return None;
                        }
                        let index = digits.parse::<u32>().ok()?;
                        Some(Self::Segment {
                            rung: rung.to_owned(),
                            index,
                        })
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Wanted {
    Linked {
        thread: ThreadId,
        link: String,
    },
    Attached {
        thread: ThreadId,
        blob: BlobId,
    },
    Preview {
        thread: ThreadId,
        blob: BlobId,
    },
    Light {
        thread: ThreadId,
        blob: BlobId,
    },
    Enclosed {
        thread: ThreadId,
        parcel: ParcelId,
        file: usize,
    },
    Video {
        thread: ThreadId,
        source: VideoSource,
        part: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Had {
    pub bytes: u64,
    pub mark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub len: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub mark: String,
    pub from: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub len: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_original: bool,
}

impl About {
    pub fn left(&self) -> u64 {
        let avail = self.size.saturating_sub(self.from);
        self.len.map_or(avail, |len| len.min(avail))
    }

    pub fn in_a_header(&self) -> String {
        let all = serde_json::to_string(self).expect("all of it is only text and numbers");
        utf8_percent_encode(&all, NON_ALPHANUMERIC).to_string()
    }

    pub fn of_a_header(text: &str) -> Option<Self> {
        let all = percent_decode_str(text).decode_utf8().ok()?;
        serde_json::from_str(&all).ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetFile {
    pub thread: ThreadId,
    pub link: String,
    #[serde(default)]
    pub from: u64,
    #[serde(default)]
    pub mark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub len: Option<u64>,
}

endpoint!(GetFile: GET "/v2/threads/{thread}/file" (thread), Read => Passed);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetVideo {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<BlobId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub part: String,
}

endpoint!(GetVideo: GET "/v2/threads/{thread}/video" (thread), Read => Passed);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetEnclosed {
    pub thread: ThreadId,
    pub parcel: ParcelId,
    pub file: usize,
    pub from: u64,
    pub mark: String,
}

impl GetEnclosed {
    pub fn path(&self) -> String {
        let asked = serde_urlencoded::to_string(self).expect("all of it is only text");
        format!("{ENCLOSED}?{asked}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatever_a_file_is_called_fits_in_a_header() {
        let about = About {
            name: "Bericht “2”\r\nx: y.pdf".into(),
            mime: UNKNOWN_KIND.into(),
            size: 7,
            mark: "a".into(),
            from: 3,
            len: None,
            is_original: false,
        };
        let header = about.in_a_header();
        assert!(header.is_ascii() && !header.contains(['\r', '\n']));
        assert_eq!(About::of_a_header(&header), Some(about));
        assert_eq!(About::of_a_header("%7B"), None);
    }

    #[test]
    fn video_part_rejects_traversal_and_accepts_expected_paths() {
        assert_eq!(VideoPart::parse("info.json"), Some(VideoPart::Info));
        assert_eq!(VideoPart::parse("poster.jpg"), Some(VideoPart::Poster));
        assert_eq!(VideoPart::parse("master.m3u8"), Some(VideoPart::Master));
        assert_eq!(
            VideoPart::parse("v/720p/index.m3u8"),
            Some(VideoPart::Playlist {
                rung: "720p".into()
            })
        );
        assert_eq!(
            VideoPart::parse("v/source/init.mp4"),
            Some(VideoPart::Init {
                rung: "source".into()
            })
        );
        assert_eq!(
            VideoPart::parse("v/480p/seg-0.m4s"),
            Some(VideoPart::Segment {
                rung: "480p".into(),
                index: 0
            })
        );
        assert_eq!(
            VideoPart::parse("v/480p/seg-12.m4s"),
            Some(VideoPart::Segment {
                rung: "480p".into(),
                index: 12
            })
        );
        for bad in [
            "",
            "../etc/passwd",
            "v/../init.mp4",
            "v/720P/init.mp4",
            "v/720p/seg-01.m4s",
            "v/720p/seg--1.m4s",
            "v/720p/other.mp4",
            "v//init.mp4",
        ] {
            assert_eq!(VideoPart::parse(bad), None, "{bad}");
        }
    }
}
