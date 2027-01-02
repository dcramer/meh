use super::{State, from_github::unsaved};
use crate::{
    Result, Step,
    base::GatewayStorage,
    shared::partial_file::{PartialFile, is_partial_file},
};
use meh_daemon_common::{
    packs::{
        Saved,
        copy::{Copy, sum_of_all},
        is_a_sum, sum_of,
    },
    private,
};
use meh_link::shared::SkillOrigin;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

pub(super) const MOST_KEPT: u64 = 1024 * 1024 * 1024;
pub(super) const NO_ROOM: &str =
    "skills on the gateway have reached the 1 GB limit. Turn one off first";
const _: () = assert!(MOST_KEPT == 1024 * 1024 * 1024);
const LONG_ENOUGH_TO_DIFFER: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Of {
    Approved,
    Newest,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Place {
    of: Of,
    source: String,
    sum: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Copies {
    folder: PathBuf,
    there: BTreeMap<Place, u64>,
}

pub(super) struct Written {
    place: Place,
    size: u64,
    partial: PartialFile,
}

pub(super) struct KeptCopy {
    place: Place,
    size: u64,
    deleted_if_dropped: Option<PathBuf>,
}

impl KeptCopy {
    pub fn place(&self) -> &Place {
        &self.place
    }

    pub fn leave_for_next_start(mut self) {
        self.deleted_if_dropped = None;
    }
}

impl Drop for KeptCopy {
    fn drop(&mut self) {
        if let Some(file) = &self.deleted_if_dropped
            && let Err(error) = private::remove(file)
        {
            tracing::warn!("exception.message" = %error, "couldn't delete a skill's files that weren't saved");
        }
    }
}

impl Written {
    pub fn stays(self) -> io::Result<KeptCopy> {
        let file = self.partial.path().with_file_name(&self.place.sum);
        let is_new = !file.exists();
        self.partial.rename_to(&self.place.sum)?;
        Ok(KeptCopy {
            place: self.place,
            size: self.size,
            deleted_if_dropped: is_new.then_some(file),
        })
    }

    pub fn reaches_disk(&self) -> io::Result<()> {
        private::bring_to_disk(self.partial.path())?;
        let mut above = self.partial.path().ancestors().skip(1);
        above
            .by_ref()
            .take(3)
            .try_for_each(private::bring_folder_to_disk)
    }
}

impl Of {
    const BOTH: [Self; 2] = [Self::Approved, Self::Newest];

    fn folder(self) -> &'static str {
        match self {
            Self::Approved => GatewayStorage::SKILLS_COPIES_NAME,
            Self::Newest => GatewayStorage::SKILLS_NEWEST_NAME,
        }
    }
}

impl Place {
    pub fn approved(from: &SkillOrigin, sum: &str) -> Self {
        Self {
            of: Of::Approved,
            source: short(&from.to_string()),
            sum: sum.to_owned(),
        }
    }

    pub fn newest(from: &SkillOrigin, mark: &str, sum: &str) -> Self {
        Self {
            of: Of::Newest,
            source: short(&format!("{from} {mark}")),
            sum: sum.to_owned(),
        }
    }

    fn folder(&self, root: &Path) -> PathBuf {
        root.join(self.of.folder()).join(&self.source)
    }

    pub fn file(&self, root: &Path) -> PathBuf {
        self.folder(root).join(&self.sum)
    }

    pub fn write(self, root: &Path, copy: &Copy) -> io::Result<Written> {
        if sum_of_all(&copy.sums()) != self.sum {
            return Err(io::Error::other("it isn't that version"));
        }
        let written = copy.written()?;
        let partial = PartialFile::in_dir(&self.folder(root))?;
        fs::write(partial.path(), &written)?;
        Ok(Written {
            place: self,
            size: written.len() as u64,
            partial,
        })
    }

    pub fn write_durable(self, root: &Path, copy: &Copy) -> io::Result<Written> {
        let written = self.write(root, copy)?;
        written.reaches_disk()?;
        Ok(written)
    }

    pub fn read(&self, root: &Path) -> Saved<(Copy, Vec<u8>)> {
        Saved::at(&self.file(root), |written| {
            Ok((Copy::read(written, &self.sum)?, written.to_vec()))
        })
    }
}

fn short(text: &str) -> String {
    let mut sum = sum_of(text.as_bytes());
    sum.truncate(LONG_ENOUGH_TO_DIFFER);
    sum
}

fn each_in(folder: &Path) -> io::Result<Vec<(String, fs::Metadata)>> {
    let all = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        all => all?,
    };
    let mut found = vec![];
    for one in all {
        let one = one?;
        let Ok(name) = one.file_name().into_string() else {
            continue;
        };
        match one.metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            about => found.push((name, about?)),
        }
    }
    Ok(found)
}

impl Copies {
    pub fn load(folder: &Path) -> io::Result<Self> {
        let folder = folder.to_owned();
        let mut there = BTreeMap::new();
        for (name, _) in each_in(&folder)? {
            if is_partial_file(&name) {
                fs::remove_file(folder.join(name))?;
            }
        }
        for of in Of::BOTH {
            for (source, _) in each_in(&folder.join(of.folder()))? {
                let its = folder.join(of.folder()).join(&source);
                for (sum, about) in each_in(&its)? {
                    if is_a_sum(&sum) {
                        let source = source.clone();
                        there.insert(Place { of, source, sum }, about.len());
                    } else if is_partial_file(&sum) {
                        fs::remove_file(its.join(sum))?;
                    }
                }
                let _ = fs::remove_dir(its);
            }
        }
        Ok(Self { folder, there })
    }

    pub fn root(&self) -> &Path {
        &self.folder
    }

    pub fn has(&self, place: &Place) -> bool {
        self.there.contains_key(place)
    }

    pub fn has_room_for<'a>(&'a self, all: impl IntoIterator<Item = &'a Written>) -> bool {
        let approved = self.there.iter().filter(|(its, _)| its.of == Of::Approved);
        let mut sizes: BTreeMap<_, _> = approved.map(|(its, size)| (its, *size)).collect();
        sizes.extend(all.into_iter().map(|its| (&its.place, its.size)));
        sizes.values().sum::<u64>() <= MOST_KEPT
    }

    pub fn has_kept(&mut self, mut kept: KeptCopy) {
        kept.deleted_if_dropped = None;
        self.counts(kept.place.clone(), kept.size);
    }

    pub fn counts(&mut self, place: Place, size: u64) {
        self.there.insert(place, size);
    }

    pub fn lost(&mut self, place: &Place) {
        self.there.remove(place);
    }

    pub fn has_unwanted(&self, wanted: &BTreeSet<Place>) -> bool {
        self.there.keys().any(|its| !wanted.contains(its))
    }

    pub fn leaves(&mut self, wanted: &BTreeSet<Place>) -> Vec<Place> {
        let mut gone = vec![];
        self.there.retain(|place, _| {
            let is_wanted = wanted.contains(place);
            if !is_wanted {
                gone.push(place.clone());
            }
            is_wanted
        });
        gone
    }

    pub fn deletes_file_of(&self, gone: &Place) -> io::Result<()> {
        match self.has(gone) {
            true => Ok(()),
            false => private::remove(&gone.file(&self.folder)),
        }
    }
}

pub(super) fn keep_approved(step: &mut Step, all: Vec<Written>) -> Result<()> {
    let mut kept = Vec::with_capacity(all.len());
    for written in all {
        kept.push(written.stays().map_err(unsaved)?);
    }
    let root = step.mine::<State>().copies.root();
    let mut synced = BTreeSet::new();
    for one in &kept {
        if synced.insert(one.place().folder(root)) {
            private::bring_folder_to_disk(&one.place().file(root)).map_err(unsaved)?;
        }
    }
    step.change(move |state: &mut State| {
        kept.into_iter().for_each(|its| state.copies.has_kept(its));
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_daemon_common::packs::copy::tests::files;

    fn from(repository: &str) -> SkillOrigin {
        SkillOrigin::Repository(repository.to_owned())
    }

    fn approved(copies: &mut Copies, repository: &str, content: &str) -> Place {
        keep(copies, content, |sum| {
            Place::approved(&from(repository), sum)
        })
    }

    fn newest(copies: &mut Copies, mark: &str) -> Place {
        keep(copies, "one", |sum| {
            Place::newest(&from("acme/skills"), mark, sum)
        })
    }

    fn keep(copies: &mut Copies, content: &str, at: impl FnOnce(&str) -> Place) -> Place {
        let copy = Copy::of(files(&[("SKILL.md", content, false)])).unwrap();
        let place = at(&sum_of_all(&copy.sums()));
        let written = place.clone().write(copies.root(), &copy).unwrap();
        assert!(copies.has_room_for([&written]));
        copies.has_kept(written.stays().unwrap());
        place
    }

    fn left_by_a_crash(folder: &Path) -> PathBuf {
        let partial = std::mem::ManuallyDrop::new(PartialFile::in_dir(folder).unwrap());
        fs::write(partial.path(), "half").unwrap();
        partial.path().to_owned()
    }

    #[test]
    fn whats_kept_is_there_after_a_restart_and_only_whats_wanted_stays() {
        let home = meh_testing::TestDir::new();
        let skills = home.join("skills");
        let mut copies = Copies::load(&skills).unwrap();
        let its = approved(&mut copies, "acme/skills", "one");
        let danas = newest(&mut copies, "dana");
        let sams = newest(&mut copies, "sam");
        let others = approved(&mut copies, "dana/skills", "one");
        let folders = [copies.root().to_owned(), its.folder(copies.root())];
        let unfinished = folders.map(|folder| left_by_a_crash(&folder));
        assert_eq!(Copies::load(&skills).unwrap(), copies);
        assert_eq!(unfinished.map(|file| file.exists()), [false, false]);
        assert_ne!(its, others, "a copy is its own source's only");
        assert_ne!(danas, sams, "and only of the account it came with");

        let gone = copies.leaves(&[its.clone()].into());
        assert!([&danas, &sams, &others].iter().all(|its| !copies.has(its)));
        gone.iter()
            .for_each(|its| copies.deletes_file_of(its).unwrap());
        assert_eq!(Copies::load(&skills).unwrap(), copies);
        assert!(matches!(its.read(copies.root()), Saved::AsItWas(_)));
        assert_eq!(others.read(copies.root()), Saved::Lacks);
        assert!(!others.folder(copies.root()).exists());
    }

    #[test]
    fn a_copy_thats_kept_again_before_its_file_is_deleted_stays() {
        let home = meh_testing::TestDir::new();
        let mut copies = Copies::load(&home.join("skills")).unwrap();
        let place = approved(&mut copies, "acme/skills", "one");
        let gone = copies.leaves(&BTreeSet::new());
        assert_eq!(gone, std::slice::from_ref(&place));
        approved(&mut copies, "acme/skills", "one");
        copies.deletes_file_of(&place).unwrap();
        assert!(matches!(place.read(copies.root()), Saved::AsItWas(_)));
    }

    #[test]
    fn a_copy_that_was_changed_isnt_given() {
        let home = meh_testing::TestDir::new();
        let mut copies = Copies::load(&home.join("skills")).unwrap();
        let place = approved(&mut copies, "acme/skills", "one");
        let other = approved(&mut copies, "acme/skills", "two");
        let at = |place: &Place| place.folder(copies.root()).join(&place.sum);
        fs::copy(at(&other), at(&place)).unwrap();
        assert_eq!(place.read(copies.root()), Saved::Differs);
    }
}
