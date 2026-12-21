use flate2::read::GzDecoder;
use meh_proto::extension::Packed;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use zip::{ZipArchive, result::ZipError};

const LARGEST_UNPACKED: u64 = 1024 * 1024 * 1024;

struct AtMost<R> {
    of: R,
    left: u64,
}

impl<R: Read> Read for AtMost<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.of.read(into)?;
        let left = self.left.checked_sub(read as u64);
        self.left = left.ok_or_else(|| io::Error::other("it's too big once it's unpacked"))?;
        Ok(read)
    }
}

fn isnt_there(file: &str) -> io::Error {
    io::Error::other(format!("{file} isn't in it"))
}

fn isnt_a_file(file: &str) -> io::Error {
    io::Error::other(format!("{file} isn't a file in it"))
}

fn keeps(mut its: impl Read, to: &Path) -> io::Result<()> {
    let kept = io::copy(&mut its, &mut File::create(to)?);
    if kept.is_err() {
        fs::remove_file(to)?;
    }
    kept.map(drop)
}

pub fn takes_out(how: Packed, archive: &Path, to: &Path) -> io::Result<()> {
    takes_at_most(LARGEST_UNPACKED, how, archive, to)
}

fn takes_at_most(left: u64, how: Packed, archive: &Path, to: &Path) -> io::Result<()> {
    let packed = File::open(archive)?;
    match how {
        Packed::Gz => {
            let of = GzDecoder::new(packed);
            keeps(AtMost { of, left }, to)
        }
        Packed::TarGz(file) => {
            let mut all = tar::Archive::new(AtMost {
                of: GzDecoder::new(packed),
                left,
            });
            for entry in all.entries()? {
                let entry = entry?;
                let path: PathBuf = entry.path()?.components().collect();
                if path.strip_prefix(".").unwrap_or(&path) != Path::new(file) {
                    continue;
                }
                if !entry.header().entry_type().is_file() {
                    return Err(isnt_a_file(file));
                }
                return keeps(entry, to);
            }
            Err(isnt_there(file))
        }
        Packed::Zip(file) => {
            let mut all = ZipArchive::new(packed).map_err(io::Error::other)?;
            let entry = all.by_name(file).map_err(|why| match why {
                ZipError::FileNotFound => isnt_there(file),
                why => io::Error::other(why),
            })?;
            if !entry.is_file() {
                return Err(isnt_a_file(file));
            }
            keeps(AtMost { of: entry, left }, to)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    use tar::EntryType;
    use zip::{ZipWriter, write::SimpleFileOptions};

    const PROGRAM: &str = "acme_1/bin/acme";

    fn in_a_tar(at: &Path) {
        let mut all = tar::Builder::new(GzEncoder::new(vec![], Compression::fast()));
        let mut add = |path: &str, kind: EntryType, text: &str| {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_size(text.len() as u64);
            if kind == EntryType::Symlink {
                header.set_link_name("/etc/passwd").unwrap();
            }
            all.append_data(&mut header, path, text.as_bytes()).unwrap();
        };
        add("acme_1/LICENSE", EntryType::Regular, "yours");
        add("acme_1/bin", EntryType::Directory, "");
        add("acme_1/link", EntryType::Symlink, "");
        add(PROGRAM, EntryType::Regular, "it");
        fs::write(at, all.into_inner().unwrap().finish().unwrap()).unwrap();
    }

    fn in_a_zip(at: &Path) {
        let mut all = ZipWriter::new(File::create(at).unwrap());
        let how = SimpleFileOptions::default();
        all.start_file("acme_1/LICENSE", how).unwrap();
        all.write_all(b"yours").unwrap();
        all.add_directory("acme_1/bin", how).unwrap();
        all.add_symlink("acme_1/link", "/etc/passwd", how).unwrap();
        all.start_file(PROGRAM, how).unwrap();
        all.write_all(b"it").unwrap();
        all.finish().unwrap();
    }

    #[test]
    fn only_the_one_that_was_named_comes_out() {
        let all = meh_testing::Folder::new();
        let (tar, zip) = (all.join("a.tar.gz"), all.join("a.zip"));
        in_a_tar(&tar);
        in_a_zip(&zip);
        let kinds: [fn(&str) -> Packed; 2] = [|file| Packed::TarGz(file), |file| Packed::Zip(file)];
        for (kind, archive) in kinds.into_iter().zip([&tar, &zip]) {
            let out = meh_testing::Folder::new();
            let to = out.join("acme");
            takes_out(kind(PROGRAM), archive, &to).unwrap();
            assert_eq!(fs::read(&to).unwrap(), b"it");
            assert_eq!(fs::read_dir(&*out).unwrap().count(), 1);
            let another = out.join("another");
            let refused = |file: &str| takes_out(kind(file), archive, &another).unwrap_err();
            for (file, why) in [
                ("bin/acme", "isn't in it"),
                ("acme_1/link", "isn't a file in it"),
                ("acme_1/bin", "isn't"),
            ] {
                let said = refused(file).to_string();
                assert!(said.contains(why), "{:?}: {said}", kind(file));
            }
            assert!(!another.exists());
        }
    }

    #[test]
    fn what_grows_too_big_is_given_up_and_leaves_nothing() {
        const MIB: usize = 1024 * 1024;
        let all = meh_testing::Folder::new();
        let [tar, zip, gz, to] = ["a.tgz", "a.zip", "a.gz", "acme"].map(|name| all.join(name));
        let mut packed = tar::Builder::new(GzEncoder::new(vec![], Compression::fast()));
        for (path, size) in [("before", MIB), ("acme", 2 * MIB)] {
            let mut header = tar::Header::new_gnu();
            header.set_size(size as u64);
            let zeros = vec![0; size];
            packed.append_data(&mut header, path, &*zeros).unwrap();
        }
        let packed = packed.into_inner().unwrap().finish().unwrap();
        assert!(packed.len() < MIB / 10);
        fs::write(&tar, packed).unwrap();
        let mut packed = ZipWriter::new(File::create(&zip).unwrap());
        packed
            .start_file("acme", SimpleFileOptions::default())
            .unwrap();
        packed.write_all(&vec![0; 2 * MIB]).unwrap();
        packed.finish().unwrap();
        let mut packed = GzEncoder::new(vec![], Compression::fast());
        packed.write_all(&vec![0; 2 * MIB]).unwrap();
        fs::write(&gz, packed.finish().unwrap()).unwrap();
        for (how, archive) in [
            (Packed::TarGz("acme"), &tar),
            (Packed::Zip("acme"), &zip),
            (Packed::Gz, &gz),
        ] {
            for most in [MIB / 2, 2 * MIB - 1] {
                let given_up = takes_at_most(most as u64, how, archive, &to);
                let why = given_up.unwrap_err().to_string();
                assert!(why.contains("too big"), "{how:?}: {why}");
                assert!(!to.exists(), "{how:?}");
            }
            takes_at_most(4 * MIB as u64, how, archive, &to).unwrap();
            assert_eq!(fs::metadata(&to).unwrap().len(), 2 * MIB as u64);
            fs::remove_file(&to).unwrap();
        }
    }
}
