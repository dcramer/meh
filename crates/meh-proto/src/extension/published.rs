use super::{Command, Download, Installed};
use std::collections::BTreeMap;

const GITHUB: &str = "https://github.com/";
const DOWNLOADS: &str = "/releases/download/";
const NPM: &str = "https://registry.npmjs.org/";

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

pub struct NpmPackage<'a> {
    pub name: &'a str,
    before: &'a str,
    after: &'a str,
}

impl<'a> NpmPackage<'a> {
    pub fn of(version: &str, its: &'a Download) -> Option<Self> {
        let (name, file) = its.url.strip_prefix(NPM)?.split_once("/-/")?;
        let short = name.rsplit('/').next()?;
        let its = file.strip_prefix(short)?.strip_prefix('-')?;
        let (before, after) = around(version, its.strip_suffix(".tgz")?)?;
        Some(Self {
            name: without(version, name)?,
            before,
            after,
        })
    }

    pub fn at(&self, version: &str) -> String {
        format!("{}{version}{}", self.before, self.after)
    }

    pub fn version_in<'v>(&self, its: &'v str) -> Option<&'v str> {
        its.strip_prefix(self.before)?.strip_suffix(self.after)
    }
}

pub enum Published<'a> {
    AtGitHub(Tag<'a>),
    AtNpm(Vec<NpmPackage<'a>>),
}

impl<'a> Published<'a> {
    fn of(version: &str, get: &'a BTreeMap<String, Download>) -> Option<Self> {
        let at_npm = || {
            let all = get.values().map(|its| NpmPackage::of(version, its));
            let all: Option<Vec<_>> = all.collect();
            all.filter(|all| !all.is_empty()).map(Self::AtNpm)
        };
        Tag::of(version, get).map(Self::AtGitHub).or_else(at_npm)
    }
}

impl Command {
    pub fn published(&self) -> Option<Published<'_>> {
        Published::of(self.version(), self.downloads())
    }
}

impl Installed {
    pub fn published(&self) -> Option<Published<'_>> {
        Published::of(&self.version, &self.get)
    }
}
