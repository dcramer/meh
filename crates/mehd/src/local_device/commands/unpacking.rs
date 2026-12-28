use flate2::read::GzDecoder;
use meh_proto::extension::Packed;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use zip::ZipArchive;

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

fn isnt_one(name: &str) -> io::Error {
    io::Error::other(format!("it needs to have one program called {name}"))
}

fn is_a_program(mode: Option<u32>) -> bool {
    mode.is_none_or(|mode| mode & 0o111 != 0)
}

fn is_called(path: &Path, name: &str) -> bool {
    path.file_name().is_some_and(|its| its == name)
}

pub fn takes_out(how: Packed, name: &str, archive: &Path, to: &Path) -> io::Result<()> {
    takes_at_most(LARGEST_UNPACKED, how, name, archive, to)
}

fn takes_at_most(left: u64, how: Packed, name: &str, archive: &Path, to: &Path) -> io::Result<()> {
    let packed = File::open(archive)?;
    match how {
        Packed::Gz => {
            let of = GzDecoder::new(packed);
            keeps(AtMost { of, left }, to)
        }
        Packed::TarGz(file) => {
            let of = GzDecoder::new(packed);
            let all = tar::Archive::new(AtMost { of, left });
            match file {
                Some(file) => takes_from_a_tar(all, file, to),
                None => {
                    let found = finds_in_a_tar(all, name, to);
                    if found.is_err() && to.exists() {
                        fs::remove_file(to)?;
                    }
                    found
                }
            }
        }
        Packed::Zip(file) => {
            let mut all = ZipArchive::new(packed).map_err(io::Error::other)?;
            let at = match file {
                Some(file) => all.index_for_name(file).ok_or_else(|| isnt_there(file))?,
                None => finds_in_a_zip(&mut all, name)?,
            };
            let entry = all.by_index(at).map_err(io::Error::other)?;
            if !entry.is_file() {
                return Err(isnt_a_file(file.unwrap_or(name)));
            }
            keeps(AtMost { of: entry, left }, to)
        }
    }
}

fn takes_from_a_tar(mut all: tar::Archive<impl Read>, file: &str, to: &Path) -> io::Result<()> {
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

fn finds_in_a_tar(mut all: tar::Archive<impl Read>, name: &str, to: &Path) -> io::Result<()> {
    let mut is_found = false;
    for entry in all.entries()? {
        let entry = entry?;
        let header = entry.header();
        let is_one = header.entry_type().is_file() && is_a_program(header.mode().ok());
        if !is_one || !is_called(&entry.path()?, name) {
            continue;
        }
        if is_found {
            return Err(isnt_one(name));
        }
        keeps(entry, to)?;
        is_found = true;
    }
    is_found.then_some(()).ok_or_else(|| isnt_one(name))
}

fn finds_in_a_zip(all: &mut ZipArchive<File>, name: &str) -> io::Result<usize> {
    let mut found = vec![];
    for at in 0..all.len() {
        let entry = all.by_index_raw(at).map_err(io::Error::other)?;
        let path = entry.name().map_err(io::Error::other)?;
        let is_one = entry.is_file() && is_a_program(entry.unix_mode());
        if is_one && is_called(Path::new(&*path), name) {
            found.push(at);
        }
    }
    match found[..] {
        [at] => Ok(at),
        _ => Err(isnt_one(name)),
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
            header.set_mode(if path == PROGRAM { 0o755 } else { 0o644 });
            if kind == EntryType::Symlink {
                header.set_link_name("/etc/passwd").unwrap();
            }
            all.append_data(&mut header, path, text.as_bytes()).unwrap();
        };
        add("acme_1/LICENSE", EntryType::Regular, "yours");
        add("acme_1/completions/acme", EntryType::Regular, "not it");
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
        all.start_file("acme_1/completions/acme", how).unwrap();
        all.write_all(b"not it").unwrap();
        all.add_directory("acme_1/bin", how).unwrap();
        all.add_symlink("acme_1/link", "/etc/passwd", how).unwrap();
        all.start_file(PROGRAM, how.unix_permissions(0o755))
            .unwrap();
        all.write_all(b"it").unwrap();
        all.finish().unwrap();
    }

    #[test]
    fn only_the_one_that_was_named_comes_out() {
        let all = meh_testing::TestDir::new();
        let (tar, zip) = (all.join("a.tar.gz"), all.join("a.zip"));
        in_a_tar(&tar);
        in_a_zip(&zip);
        let kinds: [fn(Option<&str>) -> Packed; 2] =
            [|file| Packed::TarGz(file), |file| Packed::Zip(file)];
        for (kind, archive) in kinds.into_iter().zip([&tar, &zip]) {
            let out = meh_testing::TestDir::new();
            let to = out.join("acme");
            for file in [Some(PROGRAM), None] {
                takes_out(kind(file), "acme", archive, &to).unwrap();
                assert_eq!(fs::read(&to).unwrap(), b"it");
                assert_eq!(fs::read_dir(&*out).unwrap().count(), 1);
            }
            let another = out.join("another");
            let refused =
                |file: &str| takes_out(kind(Some(file)), "acme", archive, &another).unwrap_err();
            for (file, why) in [
                ("bin/acme", "isn't in it"),
                ("acme_1/link", "isn't a file in it"),
                ("acme_1/bin", "isn't"),
            ] {
                let said = refused(file).to_string();
                assert!(said.contains(why), "{:?}: {said}", kind(Some(file)));
            }
            for name in ["LICENSE", "link", "bin", "another"] {
                let refused = takes_out(kind(None), name, archive, &another).unwrap_err();
                assert!(refused.to_string().contains("one program called"), "{name}");
            }
            assert!(!another.exists());
        }
    }

    #[test]
    fn what_isnt_a_program_never_goes_in_its_place() {
        let all = meh_testing::TestDir::new();
        let (zip, to) = (all.join("a.zip"), all.join("acme"));
        let mut zipped = ZipWriter::new(File::create(&zip).unwrap());
        for (path, mode, text) in [("bin/acme", 0o644, "no"), ("bin/acmf", 0o755, "it")] {
            let how = SimpleFileOptions::default().unix_permissions(mode);
            zipped.start_file(path, how).unwrap();
            zipped.write_all(text.as_bytes()).unwrap();
        }
        let bytes = zipped.finish().and_then(|_| Ok(fs::read(&zip)?)).unwrap();
        let mut twice = bytes.clone();
        for at in 0..twice.len() - 8 {
            if &twice[at..at + 8] == b"bin/acmf" {
                twice[at + 7] = b'e';
            }
        }
        assert_ne!(twice, bytes);
        fs::write(&zip, twice).unwrap();
        let taken = takes_out(Packed::Zip(None), "acme", &zip, &to);
        assert!(taken.is_err() || fs::read(&to).unwrap() == b"it");
    }

    #[test]
    fn two_programs_of_that_name_are_refused_and_leave_nothing() {
        let all = meh_testing::TestDir::new();
        let [tar, zip, to] = ["a.tgz", "a.zip", "acme"].map(|name| all.join(name));
        let mut packed = tar::Builder::new(GzEncoder::new(vec![], Compression::fast()));
        let mut zipped = ZipWriter::new(File::create(&zip).unwrap());
        for path in ["one/acme", "two/acme"] {
            let mut header = tar::Header::new_gnu();
            header.set_size(2);
            header.set_mode(0o755);
            packed.append_data(&mut header, path, &b"it"[..]).unwrap();
            let how = SimpleFileOptions::default().unix_permissions(0o755);
            zipped.start_file(path, how).unwrap();
            zipped.write_all(b"it").unwrap();
        }
        fs::write(&tar, packed.into_inner().unwrap().finish().unwrap()).unwrap();
        zipped.finish().unwrap();
        for (how, archive) in [(Packed::TarGz(None), &tar), (Packed::Zip(None), &zip)] {
            let refused = takes_out(how, "acme", archive, &to).unwrap_err();
            assert!(refused.to_string().contains("one program called acme"));
            assert!(!to.exists(), "{how:?}");
        }
    }

    #[test]
    fn what_grows_too_big_is_given_up_and_leaves_nothing() {
        const MIB: usize = 1024 * 1024;
        let all = meh_testing::TestDir::new();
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
            (Packed::TarGz(Some("acme")), &tar),
            (Packed::Zip(Some("acme")), &zip),
            (Packed::Gz, &gz),
        ] {
            for most in [MIB / 2, 2 * MIB - 1] {
                let given_up = takes_at_most(most as u64, how, "acme", archive, &to);
                let why = given_up.unwrap_err().to_string();
                assert!(why.contains("too big"), "{how:?}: {why}");
                assert!(!to.exists(), "{how:?}");
            }
            takes_at_most(4 * MIB as u64, how, "acme", archive, &to).unwrap();
            assert_eq!(fs::metadata(&to).unwrap().len(), 2 * MIB as u64);
            fs::remove_file(&to).unwrap();
        }
    }
}
