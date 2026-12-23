use super::endpoint::{Passed, endpoint};
use meh_proto::id::{BlobId, ParcelId, ThreadId};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};

pub const ABOUT: &str = "meh-file";
pub const ENCLOSED: &str = "/link/files";
pub const UNKNOWN_KIND: &str = "application/octet-stream";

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
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Had {
    pub bytes: u64,
    pub mark: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub mark: String,
    pub from: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_original: bool,
}

impl About {
    pub fn left(&self) -> u64 {
        self.size.saturating_sub(self.from)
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
}

endpoint!(GetFile: GET "/v2/threads/{thread}/file" (thread), Read => Passed);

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
            is_original: false,
        };
        let header = about.in_a_header();
        assert!(header.is_ascii() && !header.contains(['\r', '\n']));
        assert_eq!(About::of_a_header(&header), Some(about));
        assert_eq!(About::of_a_header("%7B"), None);
    }
}
