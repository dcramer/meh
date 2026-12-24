use crate::{
    gateway::shared::coming::{Coming, NOBODY_FINISHES, is_coming},
    packs::{
        Saved,
        copy::{Copy, sum_of_all},
        is_a_sum, sum_of,
    },
};
use meh_link::shared::SkillsFrom;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

pub(super) const MOST_KEPT: u64 = 1024 * 1024 * 1024;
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
    coming: Coming,
}

impl Written {
    pub fn stays(self) -> io::Result<(Place, u64)> {
        self.coming.stays_as(&self.place.sum)?;
        Ok((self.place, self.size))
    }
}

impl Of {
    const BOTH: [Self; 2] = [Self::Approved, Self::Newest];

    fn folder(self) -> &'static str {
        match self {
            Self::Approved => "copies",
            Self::Newest => "newest",
        }
    }
}

impl Place {
    pub fn approved(from: &SkillsFrom, sum: &str) -> Self {
        Self {
            of: Of::Approved,
            source: short(&from.to_string()),
            sum: sum.to_owned(),
        }
    }

    pub fn newest(from: &SkillsFrom, mark: &str, sum: &str) -> Self {
        Self {
            of: Of::Newest,
            source: short(&format!("{from} {mark}")),
            sum: sum.to_owned(),
        }
    }

    fn folder(&self, root: &Path) -> PathBuf {
        root.join(self.of.folder()).join(&self.source)
    }

    pub fn write(self, root: &Path, copy: &Copy) -> io::Result<Written> {
        if sum_of_all(&copy.sums()) != self.sum {
            return Err(io::Error::other("it isn't that version"));
        }
        let written = copy.written()?;
        let coming = Coming::to(&self.folder(root))?;
        fs::write(coming.path(), &written)?;
        Ok(Written {
            place: self,
            size: written.len() as u64,
            coming,
        })
    }

    pub fn read(&self, root: &Path) -> Saved<(Copy, Vec<u8>)> {
        Saved::at(&self.folder(root).join(&self.sum), |written| {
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
    pub fn load(home: &Path) -> io::Result<Self> {
        let folder = home.join("skills");
        let mut there = BTreeMap::new();
        for (name, _) in each_in(&folder)? {
            if is_coming(&name) {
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
                    } else if is_coming(&sum) {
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

    pub fn has_room_for(&self, written: &Written) -> bool {
        let approved = self.there.iter().filter(|(its, _)| its.of == Of::Approved);
        let others = approved.filter(|(its, _)| **its != written.place);
        others.map(|(_, size)| size).sum::<u64>() + written.size <= MOST_KEPT
    }

    pub fn has_kept(&mut self, (place, size): (Place, u64)) {
        self.there.insert(place, size);
    }

    pub fn lost(&mut self, place: &Place) {
        self.there.remove(place);
    }

    pub fn has_unwanted(&self, wanted: &BTreeSet<Place>) -> bool {
        self.there.keys().any(|its| !wanted.contains(its))
    }

    pub fn leaves(&mut self, wanted: &BTreeSet<Place>) -> Vec<PathBuf> {
        let folder = &self.folder;
        let mut gone = vec![];
        self.there.retain(|place, _| {
            let is_wanted = wanted.contains(place);
            if !is_wanted {
                gone.push(place.folder(folder).join(&place.sum));
            }
            is_wanted
        });
        gone
    }
}

pub(super) fn tidy(root: &Path, gone: &[PathBuf]) -> io::Result<()> {
    for file in gone {
        match fs::remove_file(file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    for of in Of::BOTH {
        let folder = root.join(of.folder());
        for (source, _) in each_in(&folder)? {
            let its = folder.join(source);
            for (name, about) in each_in(&its)? {
                let age = about.modified()?.elapsed().unwrap_or_default();
                if is_coming(&name) && age >= NOBODY_FINISHES {
                    fs::remove_file(its.join(name))?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packs::copy::tests::files;

    fn from(repository: &str) -> SkillsFrom {
        SkillsFrom::Repository(repository.to_owned())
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
        assert!(copies.has_room_for(&written));
        copies.has_kept(written.stays().unwrap());
        place
    }

    #[test]
    fn whats_kept_is_there_after_a_restart_and_only_whats_wanted_stays() {
        let home = meh_testing::Folder::new();
        let mut copies = Copies::load(&home).unwrap();
        let its = approved(&mut copies, "acme/skills", "one");
        let danas = newest(&mut copies, "dana");
        let sams = newest(&mut copies, "sam");
        let others = approved(&mut copies, "dana/skills", "one");
        assert_eq!(Copies::load(&home).unwrap(), copies);
        assert_ne!(its, others, "a copy is its own source's only");
        assert_ne!(danas, sams, "and only of the account it came with");

        let gone = copies.leaves(&[its.clone()].into());
        assert!([&danas, &sams, &others].iter().all(|its| !copies.has(its)));
        tidy(copies.root(), &gone).unwrap();
        assert_eq!(Copies::load(&home).unwrap(), copies);
        assert!(matches!(its.read(copies.root()), Saved::AsItWas(_)));
        assert_eq!(others.read(copies.root()), Saved::Lacks);
        assert!(!others.folder(copies.root()).exists());
    }

    #[test]
    fn tidying_never_gets_in_the_way_of_a_copy_thats_being_written() {
        let home = meh_testing::Folder::new();
        let copies = Copies::load(&home).unwrap();
        let copy = Copy::of(files(&[("SKILL.md", "one", false)])).unwrap();
        let place = Place::approved(&from("acme/skills"), &sum_of_all(&copy.sums()));
        let is_over = std::sync::atomic::AtomicBool::new(false);
        let order = std::sync::atomic::Ordering::Relaxed;
        std::thread::scope(|scope| {
            let tidies = scope.spawn(|| {
                while !is_over.load(order) {
                    tidy(copies.root(), &[])?;
                }
                io::Result::Ok(())
            });
            let writes = || place.clone().write(copies.root(), &copy).map(drop);
            let written: io::Result<()> = (0..2000).try_for_each(|_| writes());
            is_over.store(true, order);
            written.unwrap();
            tidies.join().unwrap().unwrap();
        });
    }

    #[test]
    fn a_copy_that_was_changed_isnt_given() {
        let home = meh_testing::Folder::new();
        let mut copies = Copies::load(&home).unwrap();
        let place = approved(&mut copies, "acme/skills", "one");
        let other = approved(&mut copies, "acme/skills", "two");
        let at = |place: &Place| place.folder(copies.root()).join(&place.sum);
        fs::copy(at(&other), at(&place)).unwrap();
        assert_eq!(place.read(copies.root()), Saved::Differs);
    }
}
