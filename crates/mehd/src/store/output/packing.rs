use super::Result;
use crate::store::File;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, Step},
    id::BlobId,
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    io::{Read, Write},
};

const ALREADY_PACKED: [&str; 3] = ["image/", "audio/", "video/"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Printed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    result: Vec<Option<Block>>,
}

pub fn step(event: &Event) -> Option<&Step> {
    match &event.kind {
        EventKind::Step(step) => Some(step),
        _ => None,
    }
}

impl Printed {
    pub fn apart(event: &Event) -> Option<(Event, Self)> {
        let whole = step(event).filter(|step| step.brief.is_none())?;
        let short = event.clone().brief();
        let left = step(&short).filter(|step| step.brief.is_some())?;
        let blocks = whole.result.iter().zip(&left.result);
        let printed = Self {
            subject: (whole.subject != left.subject).then(|| whole.subject.clone()),
            result: blocks
                .map(|(whole, left)| (whole != left).then(|| whole.clone()))
                .collect(),
        };
        Some((short, printed))
    }

    pub fn changed(&self) -> Vec<usize> {
        let blocks = self.result.iter().enumerate();
        blocks
            .filter_map(|(at, printed)| printed.as_ref().map(|_| at))
            .collect()
    }

    pub fn back_in(self, mut event: Event) -> Event {
        if let EventKind::Step(step) = &mut event.kind {
            step.brief = None;
            if let Some(subject) = self.subject {
                step.subject = subject;
            }
            for (block, printed) in step.result.iter_mut().zip(self.result) {
                if let Some(printed) = printed {
                    *block = printed;
                }
            }
        }
        event
    }
}

pub struct Packed<'a> {
    pub id: BlobId,
    pub mime: Cow<'a, str>,
    pub is_packed: bool,
    pub bytes: Cow<'a, [u8]>,
}

impl Packed<'_> {
    pub fn into_owned(self) -> Packed<'static> {
        Packed {
            id: self.id,
            mime: self.mime.into_owned().into(),
            is_packed: self.is_packed,
            bytes: self.bytes.into_owned().into(),
        }
    }
}

impl File {
    pub fn packed(&self) -> Result<Packed<'_>> {
        let (id, mime) = (self.id, self.mime.as_str());
        let is_text = mime == "image/svg+xml";
        let may_shrink = is_text || !ALREADY_PACKED.iter().any(|kind| mime.starts_with(kind));
        let packed = may_shrink.then(|| deflate(&self.bytes)).transpose()?;
        let packed = packed.filter(|packed| {
            let is_smaller = packed.len() < self.bytes.len();
            is_smaller && inflate(packed).is_ok_and(|bytes| bytes == self.bytes)
        });
        Ok(Packed {
            id,
            mime: mime.into(),
            is_packed: packed.is_some(),
            bytes: packed.map_or(Cow::Borrowed(&self.bytes), Cow::Owned),
        })
    }
}

pub fn pack(printed: &Printed) -> Result<Vec<u8>> {
    deflate(&serde_json::to_vec(printed)?)
}

pub fn unpack(packed: &[u8]) -> Result<Printed> {
    Ok(serde_json::from_slice(&inflate(packed)?)?)
}

fn deflate(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut packed = DeflateEncoder::new(vec![], Compression::fast());
    packed.write_all(bytes)?;
    Ok(packed.finish()?)
}

pub fn inflate(packed: &[u8]) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    DeflateDecoder::new(packed).read_to_end(&mut bytes)?;
    Ok(bytes)
}
