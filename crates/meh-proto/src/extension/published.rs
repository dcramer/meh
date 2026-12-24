use super::{Command, Download};
use std::collections::BTreeMap;

const GITHUB: &str = "https://github.com/";
const DOWNLOADS: &str = "/releases/download/";

fn without<'a>(version: &str, text: &'a str) -> Option<&'a str> {
    (!text.contains(version)).then_some(text)
}

fn around<'a>(version: &str, text: &'a str) -> Option<(&'a str, &'a str)> {
    let (before, after) = text.split_once(version)?;
    Some((before, without(version, after)?))
}

pub struct Tag<'a> {
    pub repository: &'a str,
    before: &'a str,
    after: &'a str,
}

fn tag_in<'a>(url: &'a str, repository: &str) -> Option<&'a str> {
    let its = url.strip_prefix(GITHUB)?.strip_prefix(repository)?;
    let (tag, _) = its.strip_prefix(DOWNLOADS)?.split_once('/')?;
    Some(tag)
}

impl<'a> Tag<'a> {
    fn of(version: &str, get: &'a BTreeMap<String, Download>) -> Option<Self> {
        let mut all = get.values().map(|its| {
            let at = its.url.strip_prefix(GITHUB)?;
            let (repository, _) = at.split_once(DOWNLOADS)?;
            let tag = tag_in(&its.url, repository)?;
            Some((repository, tag))
        });
        let (repository, tag) = all.next()??;
        let is_there_too = all.all(|its| its == Some((repository, tag)));
        let (before, after) = around(version, tag)?;
        is_there_too.then_some(Self {
            repository: without(version, repository)?,
            before,
            after,
        })
    }

    pub fn version_at<'u>(&self, url: &'u str) -> Option<&'u str> {
        let tag = tag_in(url, self.repository)?;
        tag.strip_prefix(self.before)?.strip_suffix(self.after)
    }
}

impl Command {
    pub fn tag(&self) -> Option<Tag<'_>> {
        Tag::of(self.version(), self.downloads()?)
    }
}
