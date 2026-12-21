pub mod about;

use crate::mcp::shortened;
use meh_link::{
    build::{hex, pack, unpack_at_most},
    pairing::Bytes,
    seen,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io,
    path::{Component, Path},
};

pub const MOST_BYTES: u64 = 32 * 1024 * 1024;
pub const NOT_TEXT: &str = "it isn't text";
const LONGEST_SHOWN: usize = 256 * 1024;
const LARGEST_WRITTEN: usize = 2 * MOST_BYTES as usize;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    pub skills: BTreeMap<String, BTreeMap<String, Packed>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Packed {
    pub is_program: bool,
    pub content: Bytes,
}

pub fn sum_of(bytes: &[u8]) -> String {
    hex(Sha256::new_with_prefix(bytes))
}

pub fn as_text(content: Vec<u8>) -> Result<String, String> {
    String::from_utf8(content).map_err(|_| NOT_TEXT.to_owned())
}

pub fn as_shown(text: &str) -> String {
    shortened(&seen::lines(text), LONGEST_SHOWN)
}

pub fn is_a_sum(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn is_a_name(name: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    (1..=64).contains(&name.len()) && !name.starts_with('.') && name.bytes().all(plain)
}

pub fn stays_inside(path: &str) -> bool {
    let mut parts = Path::new(path).components();
    !path.is_empty() && parts.all(|part| matches!(part, Component::Normal(_)))
}

impl Pack {
    pub fn written(&self) -> io::Result<(String, Vec<u8>)> {
        let plain = serde_json::to_vec(self)?;
        Ok((sum_of(&plain), pack(&plain)?))
    }

    pub fn read(written: &[u8], sum: &str) -> io::Result<Self> {
        let plain = unpack_at_most(written, LARGEST_WRITTEN)?;
        if sum_of(&plain) != sum {
            return Err(io::Error::other("they aren't the ones the gateway has"));
        }
        Ok(serde_json::from_slice(&plain)?)
    }

    pub fn put_in(&self, folder: &Path, is_wanted: impl Fn(&str) -> bool) -> io::Result<()> {
        for (skill, files) in self.skills.iter().filter(|(skill, _)| is_wanted(skill)) {
            if !is_a_name(skill) || !files.keys().all(|path| stays_inside(path)) {
                return Err(io::Error::other(format!("{skill} would leave its folder")));
            }
            for (path, file) in files {
                let path = folder.join(skill).join(path);
                std::fs::create_dir_all(path.parent().unwrap_or(folder))?;
                std::fs::write(&path, &file.content.0)?;
                if file.is_program {
                    make_a_program(&path)?;
                }
            }
        }
        Ok(())
    }
}

fn make_a_program(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_of(skill: &str, path: &str) -> Pack {
        let file = Packed {
            is_program: true,
            content: Bytes(b"echo hi".to_vec()),
        };
        let files = [(path.to_owned(), file)].into();
        Pack {
            skills: [(skill.to_owned(), files)].into(),
        }
    }

    #[test]
    fn a_pack_comes_back_as_it_was_and_only_with_its_own_sum() {
        let pack = pack_of("ship", "scripts/go.sh");
        let (sum, written) = pack.written().unwrap();
        assert!(is_a_sum(&sum));
        assert_eq!(Pack::read(&written, &sum).unwrap(), pack);
        assert!(Pack::read(&written, &sum_of(b"another")).is_err());
    }

    #[test]
    fn no_file_is_put_outside_its_skill() {
        let dir = meh_testing::Folder::new();
        let folder = dir.join("skills");
        for (skill, path) in [
            ("ship", "../../out"),
            ("ship", "/tmp/out"),
            ("ship", ""),
            ("..", "out"),
            (".hidden", "out"),
            ("a/b", "out"),
        ] {
            let put = pack_of(skill, path).put_in(&folder, |_| true);
            assert!(put.is_err(), "{skill} {path}");
        }
        assert!(!dir.join("out").exists());
        let pack = pack_of("ship", "scripts/go.sh");
        pack.put_in(&folder, |skill| skill != "ship").unwrap();
        assert!(!folder.exists());
        pack.put_in(&folder, |_| true).unwrap();
        let program = folder.join("ship/scripts/go.sh");
        use std::os::unix::fs::PermissionsExt;
        let mode = program.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111);
    }
}
