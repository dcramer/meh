use super::{LARGEST_WRITTEN, MOST_BYTES, Packed, stays_inside, sum_of};
use meh_link::build::{pack, unpack_at_most};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

const TOO_BIG: &str = "it's too big";
const LEADS_OUT: &str = "a file isn't in its folder";
const ANOTHER: &str = "it isn't the version that was approved";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Copy(BTreeMap<String, Packed>);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sum {
    pub sum: String,
    pub is_program: bool,
}

pub type Sums = BTreeMap<String, Sum>;

pub fn sum_of_all(sums: &Sums) -> String {
    let each = sums
        .iter()
        .map(|(path, its)| (path, &its.sum, its.is_program));
    let each: Vec<_> = each.collect();
    sum_of(&serde_json::to_vec(&each).unwrap_or_default())
}

impl Copy {
    pub fn of(files: BTreeMap<String, Packed>) -> io::Result<Self> {
        let sizes = files.values().map(|file| file.content.0.len() as u64);
        if sizes.sum::<u64>() > MOST_BYTES {
            return Err(io::Error::other(TOO_BIG));
        }
        match files.keys().all(|path| stays_inside(path)) {
            true => Ok(Self(files)),
            false => Err(io::Error::other(LEADS_OUT)),
        }
    }

    pub fn files(&self) -> &BTreeMap<String, Packed> {
        &self.0
    }

    pub fn sums(&self) -> Sums {
        let sums = self.0.iter().map(|(path, file)| {
            let its = Sum {
                sum: sum_of(&file.content.0),
                is_program: file.is_program,
            };
            (path.clone(), its)
        });
        sums.collect()
    }

    pub fn written(&self) -> io::Result<Vec<u8>> {
        pack(&serde_json::to_vec(self)?)
    }

    pub fn read(written: &[u8], sum: &str) -> io::Result<Self> {
        let Self(files) = serde_json::from_slice(&unpack_at_most(written, LARGEST_WRITTEN)?)?;
        let its = Self::of(files)?;
        match sum_of_all(&its.sums()) == sum {
            true => Ok(its),
            false => Err(io::Error::other(ANOTHER)),
        }
    }
}

#[cfg(any(test, feature = "test"))]
pub mod tests {
    use super::*;
    use meh_link::pairing::Bytes;

    pub fn files(all: &[(&str, &str, bool)]) -> BTreeMap<String, Packed> {
        let files = all.iter().map(|(path, content, is_program)| {
            let file = Packed {
                is_program: *is_program,
                content: Bytes(content.as_bytes().to_vec()),
            };
            ((*path).to_owned(), file)
        });
        files.collect()
    }

    #[cfg(test)]
    #[test]
    fn a_copy_is_only_read_as_what_its_sum_says() {
        let its = Copy::of(files(&[("scripts/go.sh", "echo hi", true)])).unwrap();
        let sum = sum_of_all(&its.sums());
        assert_eq!(Copy::read(&its.written().unwrap(), &sum).unwrap(), its);
        for other in [
            ("scripts/go.sh", "echo ho", true),
            ("scripts/go.sh", "echo hi", false),
            ("scripts/no.sh", "echo hi", true),
        ] {
            let written = Copy::of(files(&[other])).unwrap().written().unwrap();
            assert!(Copy::read(&written, &sum).is_err(), "{other:?}");
        }
    }

    #[cfg(test)]
    #[test]
    fn no_file_of_a_copy_leads_out_of_its_folder() {
        for path in ["../a", "/a", "a/../../b", ""] {
            assert!(Copy::of(files(&[(path, "", false)])).is_err(), "{path}");
            let sent = Copy(files(&[(path, "", false)]));
            let sum = sum_of_all(&sent.sums());
            assert!(Copy::read(&sent.written().unwrap(), &sum).is_err());
        }
    }
}
