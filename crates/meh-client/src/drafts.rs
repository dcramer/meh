use crate::{attachments, compose};
use meh_link::shared::PromptSource;
use meh_proto::{
    content::{Block, Size},
    event::ReplyTo,
    goal,
    id::{DraftId, FileId, MessageId, QuestionId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use storage::Shelf;

pub use storage::{Arrived, Keeper};

mod storage;
#[cfg(test)]
mod tests;

const UNREACHABLE_FOR: Duration = Duration::from_secs(90 * 24 * 60 * 60);
const NOTE_ON_A_SCREEN: &str = "note on a screen";

pub fn folder(home: &Path) -> PathBuf {
    home.join("drafts")
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Of {
    New,
    Thread(ThreadId),
    Field { thread: ThreadId, on: String },
}

impl Of {
    pub fn note(thread: ThreadId) -> Self {
        let on = NOTE_ON_A_SCREEN.to_owned();
        Self::Field { thread, on }
    }

    pub fn keyed(key: &str) -> Option<Self> {
        match key {
            compose::NEW => Some(Self::New),
            key => key.parse().ok().map(Self::Thread),
        }
    }

    pub fn key(&self) -> Option<String> {
        match self {
            Self::New => Some(compose::NEW.to_owned()),
            Self::Thread(thread) => Some(thread.to_string()),
            Self::Field { .. } => None,
        }
    }

    fn thread(&self) -> Option<ThreadId> {
        match self {
            Self::New => None,
            Self::Thread(thread) | Self::Field { thread, .. } => Some(*thread),
        }
    }
}

#[derive(Clone, Debug)]
enum Kept {
    At(PathBuf),
    Brought(Arc<storage::Brought>),
    Here(Arc<[u8]>),
}

impl Default for Kept {
    fn default() -> Self {
        Self::Here(Arc::default())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attached {
    pub id: FileId,
    pub name: String,
    bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<Size>,
    #[serde(skip)]
    kept: Kept,
}

impl PartialEq for Attached {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Attached {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn size(&self) -> Option<Size> {
        self.size
    }

    pub fn in_memory(&self) -> Option<Arc<[u8]>> {
        match &self.kept {
            Kept::Here(bytes) => Some(Arc::clone(bytes)),
            Kept::At(_) | Kept::Brought(_) => None,
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match &self.kept {
            Kept::At(path) => Some(path),
            Kept::Brought(file) => Some(file.path()),
            Kept::Here(_) => None,
        }
    }

    pub fn read(&self) -> io::Result<Vec<u8>> {
        match &self.kept {
            Kept::At(path) => fs::read(path),
            Kept::Brought(file) => fs::read(file.path()),
            Kept::Here(bytes) => Ok(bytes.to_vec()),
        }
    }
}

pub enum Brings {
    Bytes(Vec<u8>),
    File(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Back {
    Message(MessageId),
    Answer { question: QuestionId, at_ms: u64 },
}

#[derive(Clone, Copy, Debug)]
pub struct Returned {
    pub back: Back,
    pub draft: Option<DraftId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Going {
    draft: DraftId,
    text: String,
    attached: Vec<Attached>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_to: Option<ReplyTo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_snapshot: Option<Attached>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact_origin: Option<meh_proto::artifact::ArtifactMessageOrigin>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    id: DraftId,
    of: Of,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    back: Option<Back>,
    changed_ms: u64,
    pub text: String,
    pub attached: Vec<Attached>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<ReplyTo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_snapshot: Option<Attached>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_origin: Option<meh_proto::artifact::ArtifactMessageOrigin>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_goal: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    going: Vec<Going>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompt_source: Option<PromptSource>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    needs_project: bool,
}

fn ids(files: &[Attached]) -> impl Iterator<Item = FileId> {
    files.iter().map(|file| file.id)
}

impl Draft {
    fn new(of: Of, now_ms: u64) -> Self {
        Self {
            id: DraftId::made_at(now_ms),
            of,
            back: None,
            changed_ms: now_ms,
            text: String::new(),
            attached: vec![],
            reply_to: None,
            reply_snapshot: None,
            artifact_origin: None,
            is_goal: false,
            going: vec![],
            prompt_source: None,
            needs_project: false,
        }
    }

    fn is_worth_keeping(&self) -> bool {
        !self.text.trim().is_empty()
            || !self.attached.is_empty()
            || self.reply_to.is_some()
            || self.artifact_origin.is_some()
            || !self.going.is_empty()
    }

    fn is_untouched(&self) -> bool {
        let has_nothing = self.text.is_empty()
            && self.attached.is_empty()
            && self.reply_to.is_none()
            && self.artifact_origin.is_none();
        has_nothing && self.going.is_empty()
    }

    fn files(&self) -> impl Iterator<Item = &Attached> {
        let going = self
            .going
            .iter()
            .flat_map(|part| part.attached.iter().chain(part.reply_snapshot.as_ref()));
        self.attached
            .iter()
            .chain(self.reply_snapshot.as_ref())
            .chain(going)
    }

    fn after(&self, sent: &Origin, now_ms: u64) -> Self {
        let stays = |file: &&Attached| !sent.files.contains(&file.id);
        Self {
            text: sent.stays.clone(),
            attached: self.attached.iter().filter(stays).cloned().collect(),
            reply_to: None,
            reply_snapshot: None,
            artifact_origin: None,
            is_goal: self.is_goal && !sent.stays.trim().is_empty(),
            going: self.going.clone(),
            ..Self::new(self.of.clone(), now_ms)
        }
    }

    fn goes(&self, sent: &Origin) -> Going {
        let text = self.text.strip_suffix(&*sent.stays);
        let went = |file: &&Attached| sent.files.contains(&file.id);
        let text = text.unwrap_or(&self.text).trim_end();
        Going {
            draft: self.id,
            text: text.to_owned(),
            attached: self.attached.iter().filter(went).cloned().collect(),
            reply_to: self.reply_to.clone(),
            reply_snapshot: self.reply_snapshot.clone(),
            artifact_origin: self.artifact_origin.clone(),
        }
    }

    fn joins(&mut self, went: Going) {
        self.text = compose::above(&went.text, &self.text);
        self.attached.splice(0..0, went.attached);
        if self.reply_to.is_none() {
            self.reply_to = went.reply_to;
            self.reply_snapshot = went.reply_snapshot;
        }
        if self.artifact_origin.is_none() {
            self.artifact_origin = went.artifact_origin;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub of: Of,
    draft: DraftId,
    stays: String,
    files: Vec<FileId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Posted {
    of: Of,
    draft: DraftId,
    text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wrote {
    pub text: String,
    pub of: Option<Of>,
}

impl Wrote {
    pub fn into(of: Of, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            of: Some(of),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Written {
    pub content: Vec<Block>,
    pub files: Vec<Attached>,
    pub origin: Option<Origin>,
    pub reply_to: Option<ReplyTo>,
}

impl From<Vec<Block>> for Written {
    fn from(content: Vec<Block>) -> Self {
        Self {
            content,
            files: vec![],
            origin: None,
            reply_to: None,
        }
    }
}

pub struct Drafts {
    shelf: Shelf,
    trouble: Option<String>,
    all: BTreeMap<Of, Draft>,
}

impl Drafts {
    pub fn memory() -> Self {
        Self {
            shelf: Shelf::memory(),
            trouble: None,
            all: BTreeMap::new(),
        }
    }

    pub fn only_here(folder: &Path, why: String) -> Self {
        Self {
            shelf: Shelf::broken(folder, why.clone()),
            trouble: Some(why),
            ..Self::memory()
        }
    }

    pub fn open<'a>(
        folder: &Path,
        older: impl FnOnce() -> Result<Vec<(Of, String)>, String>,
        sent: impl IntoIterator<Item = &'a Origin>,
        now_ms: u64,
    ) -> Result<Self, String> {
        let brings = || {
            let mut all = BTreeMap::new();
            for (of, text) in older()? {
                let new = || Draft::new(of.clone(), now_ms);
                let draft = all.entry(of.clone()).or_insert_with(new);
                draft.text = compose::above(&draft.text, &text);
            }
            Ok(all.into_values().filter(Draft::is_worth_keeping).collect())
        };
        let shelf = Shelf::open(folder, brings)?;
        let sent: BTreeMap<_, _> = sent.into_iter().map(|its| (its.draft, its)).collect();
        let (read, is_all) = shelf.read().map_err(|error| error.to_string())?;
        let mut all = BTreeMap::new();
        for before in read {
            let mut draft = match sent.get(&before.id) {
                Some(sent) => before.after(sent, now_ms),
                None => before.clone(),
            };
            for went in std::mem::take(&mut draft.going).into_iter().rev() {
                if !sent.contains_key(&went.draft) {
                    draft.joins(went);
                }
            }
            if std::mem::take(&mut draft.is_goal) {
                draft.text = goal::to_command(&draft.text);
            }
            if draft != before {
                shelf.save_soonest(
                    &draft.of,
                    Some(&draft).filter(|it| it.is_worth_keeping()),
                    vec![],
                );
            }
            if draft.is_worth_keeping() {
                all.insert(draft.of.clone(), draft);
            }
        }
        if is_all {
            shelf.sweep(all.values());
        }
        Ok(Self {
            shelf,
            trouble: None,
            all,
        })
    }

    pub fn of(&self, of: &Of) -> Option<&Draft> {
        self.all.get(of)
    }

    pub fn text(&self, of: &Of) -> &str {
        self.of(of).map_or("", |draft| &draft.text)
    }

    pub fn attached(&self, of: &Of) -> &[Attached] {
        self.of(of).map_or(&[], |draft| &draft.attached)
    }

    pub fn reply_to(&self, of: &Of) -> Option<&ReplyTo> {
        self.of(of).and_then(|draft| draft.reply_to.as_ref())
    }

    pub fn artifact_origin(&self, of: &Of) -> Option<&meh_proto::artifact::ArtifactMessageOrigin> {
        self.of(of).and_then(|draft| draft.artifact_origin.as_ref())
    }

    pub fn reply_snapshot(&self, of: &Of) -> Option<&Attached> {
        self.of(of).and_then(|draft| draft.reply_snapshot.as_ref())
    }

    pub fn prompt_source(&self, of: &Of) -> Option<&PromptSource> {
        self.of(of).and_then(|draft| draft.prompt_source.as_ref())
    }

    pub fn needs_project(&self) -> bool {
        self.of(&Of::New).is_some_and(|draft| draft.needs_project)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Of, &Draft)> {
        self.all.iter()
    }

    pub fn came_back(&self) -> impl Iterator<Item = Back> {
        self.all.values().filter_map(|draft| draft.back)
    }

    pub fn keeper(&self) -> Keeper {
        self.shelf.keeper()
    }

    fn change(&mut self, of: &Of, now_ms: u64, change: impl FnOnce(&mut Draft)) -> bool {
        let known = self.all.remove(of);
        let new = || Draft::new(of.clone(), now_ms);
        let mut draft = known.clone().unwrap_or_else(new);
        change(&mut draft);
        let is_changed = match &known {
            Some(known) => *known != draft,
            None => !draft.is_untouched(),
        };
        if !is_changed {
            self.all.extend(known.map(|known| (of.clone(), known)));
            return false;
        }
        draft.changed_ms = now_ms;
        let had = known.iter().flat_map(|known| {
            ids(&known.attached).chain(known.reply_snapshot.as_ref().map(|file| file.id))
        });
        let gone = had.filter(|file| {
            !ids(&draft.attached)
                .chain(draft.reply_snapshot.as_ref().map(|file| file.id))
                .any(|its| its == *file)
        });
        let gone = gone.collect();
        if draft.text.trim().is_empty() && draft.attached.is_empty() {
            (draft.id, draft.back) = (DraftId::made_at(now_ms), None);
            draft.prompt_source = None;
            draft.needs_project = false;
            draft.artifact_origin = None;
        }
        let kept = Some(draft.clone()).filter(Draft::is_worth_keeping);
        self.shelf.save(of, kept, gone);
        if !draft.is_untouched() {
            self.all.insert(of.clone(), draft);
        }
        true
    }

    pub fn types(&mut self, of: &Of, text: &str, now_ms: u64) -> bool {
        self.change(of, now_ms, |draft| text.clone_into(&mut draft.text))
    }

    pub fn set_artifact_origin(
        &mut self,
        of: &Of,
        origin: Option<meh_proto::artifact::ArtifactMessageOrigin>,
        now_ms: u64,
    ) -> bool {
        self.change(of, now_ms, |draft| draft.artifact_origin = origin)
    }

    pub fn prefill_artifact_message(
        &mut self,
        of: &Of,
        origin: meh_proto::artifact::ArtifactMessageOrigin,
        text: &str,
        now_ms: u64,
    ) -> bool {
        self.change(of, now_ms, |draft| {
            let trimmed = text.trim();
            let existing = draft.text.trim_end();
            if existing.trim().is_empty() {
                draft.text = trimmed.to_owned();
            } else {
                let already_at_end = existing == trimmed
                    || existing
                        .strip_suffix(trimmed)
                        .is_some_and(|prefix| prefix.ends_with('\n'));
                if !already_at_end {
                    draft.text = format!("{existing}\n\n{trimmed}");
                }
            }
            draft.reply_to = None;
            draft.reply_snapshot = None;
            draft.prompt_source = None;
            if !matches!(of, Of::New) {
                draft.needs_project = false;
            }
            draft.artifact_origin = Some(origin);
        })
    }

    pub fn replace_artifact_message(
        &mut self,
        of: &Of,
        origin: meh_proto::artifact::ArtifactMessageOrigin,
        text: &str,
        needs_project: bool,
        now_ms: u64,
    ) -> bool {
        self.change(of, now_ms, |draft| {
            draft.id = DraftId::made_at(now_ms);
            draft.back = None;
            draft.text = text.trim().to_owned();
            draft.attached.clear();
            draft.reply_to = None;
            draft.reply_snapshot = None;
            draft.prompt_source = None;
            draft.needs_project = needs_project;
            draft.artifact_origin = Some(origin);
        })
    }

    pub fn set_reply_to(&mut self, of: &Of, reply_to: Option<ReplyTo>, now_ms: u64) -> bool {
        self.set_reply_to_with_snapshot(of, reply_to, None, now_ms)
    }

    pub fn set_reply_to_with_snapshot(
        &mut self,
        of: &Of,
        reply_to: Option<ReplyTo>,
        snapshot: Option<Vec<u8>>,
        now_ms: u64,
    ) -> bool {
        let (reply_to, kept_snapshot) = match (reply_to, snapshot) {
            (Some(mut reply), Some(bytes)) => {
                let file_name = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                    "reply-snapshot.jpg"
                } else {
                    "reply-snapshot.png"
                };
                match self.keeper().keep(file_name, Brings::Bytes(bytes), now_ms) {
                    Ok(brought) => {
                        let file = self.shelf.takes_in(brought);
                        reply.has_snapshot = file.is_some();
                        (Some(reply), file)
                    }
                    Err(_) => {
                        reply.has_snapshot = false;
                        (Some(reply), None)
                    }
                }
            }
            (Some(mut reply), None) => {
                reply.has_snapshot = false;
                (Some(reply), None)
            }
            (None, _) => (None, None),
        };
        self.change(of, now_ms, |draft| {
            draft.reply_to = reply_to;
            draft.reply_snapshot = kept_snapshot;
        })
    }

    pub fn replace_prompt(
        &mut self,
        text: &str,
        source: Option<PromptSource>,
        needs_project: bool,
        now_ms: u64,
    ) -> bool {
        self.change(&Of::New, now_ms, |draft| {
            draft.id = DraftId::made_at(now_ms);
            draft.back = None;
            text.clone_into(&mut draft.text);
            draft.attached.clear();
            draft.reply_to = None;
            draft.reply_snapshot = None;
            draft.artifact_origin = None;
            draft.prompt_source = source;
            draft.needs_project = needs_project;
        })
    }

    pub fn clear_prompt_source(&mut self, of: &Of, now_ms: u64) -> bool {
        self.change(of, now_ms, |draft| {
            draft.prompt_source = None;
            draft.needs_project = false;
        })
    }

    pub fn clear_needs_project(&mut self, now_ms: u64) -> bool {
        self.change(&Of::New, now_ms, |draft| {
            draft.needs_project = false;
        })
    }

    pub fn attaches(&mut self, of: &Of, brought: Arrived, now_ms: u64) {
        if let Some(file) = self.shelf.takes_in(brought) {
            self.change(of, now_ms, |draft| draft.attached.push(file));
        }
    }

    pub fn detaches(&mut self, of: &Of, file: FileId, now_ms: u64) -> bool {
        self.change(of, now_ms, |draft| {
            draft.attached.retain(|its| its.id != file);
        })
    }

    pub fn puts_back(
        &mut self,
        of: &Of,
        text: &str,
        content: &[Block],
        returned: Option<Returned>,
        now_ms: u64,
    ) -> Result<(), String> {
        self.puts_back_with_files(of, text, content, &[], returned, now_ms)
    }

    pub fn puts_back_with_files(
        &mut self,
        of: &Of,
        text: &str,
        content: &[Block],
        kept_files: &[Attached],
        returned: Option<Returned>,
        now_ms: u64,
    ) -> Result<(), String> {
        let keeper = self.keeper();
        let files = content.iter().filter_map(attachments::bytes);
        let files = files.map(|(name, bytes)| keeper.keep(&name, Brings::Bytes(bytes), now_ms));
        let files = files.map(|kept| kept.map(|brought| brought.file));
        let mut files: Vec<_> = files.collect::<Result<_, _>>()?;
        files.splice(0..0, kept_files.iter().cloned());
        let kept_ids: BTreeSet<_> = kept_files.iter().map(|file| file.id).collect();
        let mut draft = match self.of(of) {
            Some(draft) => draft.clone(),
            None => Draft::new(of.clone(), now_ms),
        };
        draft.changed_ms = now_ms;
        let mut gone = vec![];
        if let Some(Returned { back, draft: went }) = returned {
            draft.back = Some(back);
            let went = draft.going.extract_if(.., |part| Some(part.draft) == went);
            gone = went
                .flat_map(|part| part.attached.into_iter().chain(part.reply_snapshot))
                .map(|file| file.id)
                .filter(|id| !kept_ids.contains(id))
                .collect();
        }
        draft.text = compose::above(text, &draft.text);
        draft.attached.splice(0..0, files);
        draft.prompt_source = None;
        draft.needs_project = false;
        if !draft.is_worth_keeping() {
            return Ok(());
        }
        self.shelf.save_now(of, Some(&draft), gone)?;
        self.all.insert(of.clone(), draft);
        Ok(())
    }

    pub fn puts_words_back(&mut self, of: &Of, words: &str, now_ms: u64) {
        if self.puts_back(of, words, &[], None, now_ms).is_err() {
            let text = compose::above(words, self.text(of));
            self.types(of, &text, now_ms);
        }
    }

    pub fn typed(&self, of: &Of, text: &str) -> Option<Origin> {
        let draft = self.of(of)?;
        let stays = compose::without(text, &draft.text);
        (stays != draft.text).then(|| Origin {
            of: of.clone(),
            draft: draft.id,
            stays,
            files: vec![],
        })
    }

    pub fn says(&self, of: &Of, text: &str) -> Option<Posted> {
        let draft = self.of(of)?;
        Some(Posted {
            of: of.clone(),
            draft: draft.id,
            text: text.trim().to_owned(),
        })
    }

    pub fn has_said(&mut self, said: &Posted, now_ms: u64) -> bool {
        let its = self.of(&said.of).filter(|draft| draft.id == said.draft);
        let rest = its.and_then(|draft| draft.text.trim_start().strip_prefix(&*said.text));
        let is_there = |rest: &str| rest.is_empty() || rest.starts_with(char::is_whitespace);
        if !rest.is_some_and(is_there) {
            return false;
        }
        let origin = self.typed(&said.of, &said.text);
        self.takes(origin, true, now_ms);
        true
    }

    pub fn written(&self, of: &Of, text: &str, files: &[FileId]) -> Result<Written, String> {
        let text = text.trim();
        let mut attached: Vec<_> = self
            .attached(of)
            .iter()
            .filter(|file| files.contains(&file.id))
            .cloned()
            .collect();
        if attached.len() != files.len() {
            return Err("a file you attached isn't there any more".into());
        }
        let mut reply_to = self.reply_to(of).cloned();
        if let (Some(reply), Some(snapshot)) = (reply_to.as_mut(), self.reply_snapshot(of).cloned())
        {
            attached.insert(0, snapshot);
            reply.has_snapshot = true;
        } else if let Some(reply) = reply_to.as_mut() {
            reply.has_snapshot = false;
        }
        Ok(Written {
            content: attachments::with_text([], text),
            files: attached,
            origin: self.of(of).map(|draft| Origin {
                of: of.clone(),
                draft: draft.id,
                stays: compose::without(text, &draft.text),
                files: files.to_vec(),
            }),
            reply_to,
        })
    }

    pub fn noted(&self, thread: ThreadId, things: &[String], text: &str) -> Written {
        let things = things.iter().filter_map(|said| attachments::pointed(said));
        Written {
            content: attachments::with_text(things, text),
            files: vec![],
            origin: self.typed(&Of::note(thread), text),
            reply_to: None,
        }
    }

    pub fn takes(&mut self, sent: Option<Origin>, is_kept: bool, now_ms: u64) {
        let Some(sent) = sent else { return };
        let draft = self.all.get(&sent.of).filter(|it| it.id == sent.draft);
        let Some(draft) = draft else { return };
        let mut rest = draft.after(&sent, now_ms);
        if !is_kept {
            rest.going.push(draft.goes(&sent));
        }
        let mut gone = if is_kept { sent.files } else { vec![] };
        if is_kept && let Some(snapshot) = &draft.reply_snapshot {
            gone.push(snapshot.id);
        }
        self.puts(rest, gone);
    }

    fn puts(&mut self, draft: Draft, gone: Vec<FileId>) {
        let of = draft.of.clone();
        let kept = Some(&draft).filter(|draft| draft.is_worth_keeping());
        self.shelf.save_soonest(&of, kept, gone);
        match draft.is_untouched() {
            true => self.all.remove(&of),
            false => self.all.insert(of, draft),
        };
    }

    pub fn has_left(&self) -> bool {
        self.all.values().any(|draft| !draft.going.is_empty())
    }

    pub fn lets_go(&mut self, needed: &BTreeSet<DraftId>) {
        let is_done = |part: &Going| !needed.contains(&part.draft);
        let its = self.all.values().filter(|it| it.going.iter().any(is_done));
        for mut draft in its.cloned().collect::<Vec<_>>() {
            let done = draft.going.extract_if(.., |part| is_done(part));
            let gone = done
                .flat_map(|part| part.attached.into_iter().chain(part.reply_snapshot))
                .map(|file| file.id);
            let gone = gone.collect();
            self.puts(draft, gone);
        }
    }

    fn forget_if(&mut self, is_gone: impl Fn(&Draft) -> bool) {
        for (of, draft) in self.all.extract_if(.., |_, draft| is_gone(draft)) {
            let files = draft.files().map(|file| file.id).collect();
            self.shelf.save_soonest(&of, None, files);
        }
    }

    pub fn is_deleted(&mut self, thread: ThreadId) {
        self.forget_if(|draft| draft.of.thread() == Some(thread));
    }

    pub fn tidy(&mut self, is_listed: impl Fn(ThreadId) -> bool, now_ms: u64) {
        let unreachable_for = UNREACHABLE_FOR.as_millis() as u64;
        self.forget_if(|draft| {
            let is_old = now_ms.saturating_sub(draft.changed_ms) > unreachable_for;
            is_old && draft.of.thread().is_some_and(|thread| !is_listed(thread))
        });
    }

    pub fn forget_all(&mut self) {
        self.all.clear();
        self.shelf.starts_over();
    }

    pub fn couldnt_save(&mut self) -> Option<String> {
        self.trouble.take().or_else(|| self.shelf.trouble())
    }

    pub fn flush(&self) {
        self.shelf.flush();
    }
}

impl Origin {
    pub fn draft(&self) -> DraftId {
        self.draft
    }
}

#[cfg(test)]
mod artifact_origin_tests {
    use super::*;
    use meh_proto::{artifact::ArtifactMessageOrigin, id::ArtifactId};
    use meh_testing::TestDir;

    #[test]
    fn artifact_origin_persists_across_restart_and_preserves_existing_draft() {
        let dir = TestDir::new();
        let thread = ThreadId::made_at(1);
        let of = Of::Thread(thread);
        let origin = ArtifactMessageOrigin {
            artifact: ArtifactId::made_at(2),
            name: "City Map".to_owned(),
        };

        let mut drafts = Drafts::open(&dir, || Ok(vec![]), &[], 100).unwrap();
        drafts.types(&of, "Draft note", 101);
        drafts.prefill_artifact_message(&of, origin.clone(), "Build granary at (4, 9)", 102);
        drafts.flush();

        let reloaded = Drafts::open(&dir, || Ok(vec![]), &[], 200).unwrap();
        assert_eq!(reloaded.text(&of), "Draft note\n\nBuild granary at (4, 9)");
        assert_eq!(reloaded.artifact_origin(&of), Some(&origin));

        let mut cleared = reloaded;
        cleared.types(&of, "", 201);
        assert_eq!(cleared.artifact_origin(&of), None);
    }

    #[test]
    fn prefill_artifact_message_deduplicates_and_clears_reply_to() {
        let thread = ThreadId::made_at(1);
        let of = Of::Thread(thread);
        let art = ArtifactId::made_at(2);
        let origin = ArtifactMessageOrigin {
            artifact: art,
            name: "City Map".to_owned(),
        };

        let mut drafts = Drafts::memory();
        drafts.types(&of, "Draft note", 100);
        drafts.set_reply_to(
            &of,
            Some(meh_proto::event::ReplyTo::artifact(art, "City Map".into())),
            101,
        );
        drafts.prefill_artifact_message(&of, origin.clone(), "Sync save", 102);
        assert_eq!(drafts.text(&of), "Draft note\n\nSync save");
        assert_eq!(drafts.artifact_origin(&of), Some(&origin));
        assert_eq!(drafts.reply_to(&of), None);

        drafts.prefill_artifact_message(&of, origin.clone(), "Sync save", 103);
        assert_eq!(drafts.text(&of), "Draft note\n\nSync save");
        assert_eq!(drafts.artifact_origin(&of), Some(&origin));
    }

    #[test]
    fn replace_prompt_clears_stale_artifact_origin() {
        let origin = ArtifactMessageOrigin {
            artifact: ArtifactId::made_at(2),
            name: "City Map".to_owned(),
        };
        let mut drafts = Drafts::memory();
        drafts.prefill_artifact_message(&Of::New, origin, "From map", 100);
        assert!(drafts.artifact_origin(&Of::New).is_some());

        drafts.replace_prompt("Extension prompt", None, false, 101);
        assert_eq!(drafts.text(&Of::New), "Extension prompt");
        assert_eq!(drafts.artifact_origin(&Of::New), None);
    }
}
