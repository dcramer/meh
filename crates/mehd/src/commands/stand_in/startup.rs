use super::places;
use crate::processes::Environment;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const GIVES_BACK: &str = include_str!("gives_back.sh");
const AFTER_BASH: &str = include_str!("after.bash");
const AROUND_ZSH: &str = include_str!("around.zsh");

const BASH_READS: &str = "BASH_ENV";
const ZSH_READS_FROM: &str = "ZDOTDIR";
const WRITTEN_LAST: &str = ".zshenv";

const EVERYONES_FOR_ZSH: [&str; 6] = [
    "zshenv",
    "zprofile",
    "zlogin",
    "zsh/zshenv",
    "zsh/zprofile",
    "zsh/zlogin",
];
const EVERYONES_FOR_BASH: [&str; 3] = ["profile", "bashrc", "bash.bashrc"];
const MORE_FOR_BASH: &str = "profile.d";
const OWN_FOR_BASH: [&str; 4] = [".bash_profile", ".bash_login", ".profile", ".bashrc"];

fn for_bash(folder: &Path) -> PathBuf {
    folder.with_extension("bash")
}

fn for_zsh(folder: &Path) -> PathBuf {
    folder.with_extension("zsh")
}

fn mentions(file: PathBuf, any: &[&str]) -> bool {
    let text = fs::read(file).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    any.iter().any(|word| text.contains(word))
}

fn are_used_before_our_turn(etc: &Path, home: &Path) -> bool {
    let more = fs::read_dir(etc.join(MORE_FOR_BASH)).into_iter().flatten();
    let more = more.flatten().map(|entry| entry.path());
    let mut for_bash = (EVERYONES_FOR_BASH.iter().map(|file| etc.join(file)))
        .chain(OWN_FOR_BASH.iter().map(|file| home.join(file)))
        .chain(more);
    let mut for_zsh = EVERYONES_FOR_ZSH.iter().map(|file| etc.join(file));
    for_zsh.any(|file| mentions(file, &[BASH_READS, ZSH_READS_FROM]))
        || for_bash.any(|file| mentions(file, &[BASH_READS, "$ZDOTDIR", "${ZDOTDIR"]))
}

pub fn puts_it_first_after_startup(
    folder: &Path,
    given: impl Fn(&str) -> Option<String>,
) -> Environment {
    puts_it_first(folder, Path::new("/etc"), given)
}

fn puts_it_first(folder: &Path, etc: &Path, given: impl Fn(&str) -> Option<String>) -> Environment {
    let mut all = Environment::new();
    let (bash, zsh) = (for_bash(folder), for_zsh(folder));
    let is_laid_out = bash.is_file() && zsh.join(WRITTEN_LAST).is_file();
    let home = given("HOME").unwrap_or_default();
    if !is_laid_out || are_used_before_our_turn(etc, Path::new(&home)) {
        return all;
    }
    for (name, ours) in [(BASH_READS, bash), (ZSH_READS_FROM, zsh)] {
        all.extend(given(name).map(|its| (format!("MEH_{name}"), its)));
        all.insert(name.to_owned(), ours.display().to_string());
    }
    all
}

fn reads_theirs(file: &str) -> String {
    let its = format!("\"${{ZDOTDIR-$HOME}}/{file}\"");
    format!("[[ ! -r {its} ]] || . {its}\n")
}

pub fn lay_out(folder: &Path) -> io::Result<()> {
    let (bash, zsh) = (for_bash(folder), for_zsh(folder));
    let mut knows = String::new();
    for (name, path) in [("first", folder), ("bash", &bash), ("zsh", &zsh)] {
        let path = path.to_string_lossy();
        let path = shlex::try_quote(&path).map_err(io::Error::other)?;
        knows += &format!("_meh_{name}={path}\n");
    }
    knows += GIVES_BACK;
    places(&bash, &format!("{knows}{AFTER_BASH}"), 0o644)?;
    fs::create_dir_all(&zsh)?;
    for (file, before, after) in [
        (".zlogin", "_meh_gives_back\n", "_meh_ends\n"),
        (".zprofile", "_meh_gives_back\n", "_meh_goes_on\n"),
        (
            WRITTEN_LAST,
            &format!("{knows}{AROUND_ZSH}"),
            "_meh_goes_on\n",
        ),
    ] {
        let reads = reads_theirs(file);
        places(&zsh.join(file), &format!("{before}{reads}{after}"), 0o644)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const BASH_SAYS: &str = "echo \"path=$PATH\"; env | sort; set -o; compgen -v; declare -F";
    const ZSH_SAYS: &str = "echo \"path=$PATH\"; env | sort; setopt; typeset +; typeset +f";

    struct Person(meh_testing::Folder);

    impl Person {
        fn with(files: &[(&str, &str)]) -> Self {
            let home = meh_testing::Folder::new();
            for (file, more) in files {
                let its = home.join(file);
                fs::create_dir_all(its.parent().unwrap()).unwrap();
                let says = format!("echo {file} \"${{ZSH_VERSION:+${{ZDOTDIR-none}}}}\"");
                let text = format!("{says}\nexport PATH=\"/of/{file}:$PATH\"\n{more}\n");
                fs::write(its, text).unwrap();
            }
            Self(home)
        }

        fn runs(&self, shell: &str, flag: &str, script: &str, given: &Environment) -> String {
            let ran = Command::new(shell)
                .args([flag, script])
                .env_clear()
                .envs(given)
                .env("HOME", &*self.0)
                .env("PATH", "/usr/bin:/bin")
                .current_dir(&self.0)
                .output()
                .unwrap();
            let said = [ran.stdout, ran.stderr].concat();
            String::from_utf8(said).unwrap()
        }

        fn starts_as_before(&self, shell: &str, flag: &str, script: &str, given: &[(&str, &str)]) {
            let folder = self.0.join("a b/bin");
            fs::create_dir_all(&folder).unwrap();
            lay_out(&folder).unwrap();
            let own = given.iter().map(|(name, its)| (*name, (*its).to_owned()));
            let own: Environment = own.map(|(name, its)| (name.to_owned(), its)).collect();
            let mut ours = own.clone();
            let given = |name: &str| own.get(name).cloned();
            ours.extend(puts_it_first(&folder, &self.0.join("etc"), given));

            let before = self.runs(shell, flag, script, &own);
            let path = before.lines().find_map(|line| line.strip_prefix("path="));
            let path = path.unwrap_or_else(|| panic!("{shell}: {before}"));
            let expected = before.replace(path, &format!("{}:{path}", folder.display()));
            assert_eq!(self.runs(shell, flag, script, &ours), expected, "{shell}");
        }
    }

    fn installed(shell: &str) -> bool {
        Command::new(shell).args(["-c", ":"]).status().is_ok()
    }

    fn zsh_starts_as_before(files: &[(&str, &str)], given: &[(&str, &str)]) {
        if installed("zsh") {
            let person = Person::with(files);
            for flag in ["-lc", "-c"] {
                person.starts_as_before("zsh", flag, ZSH_SAYS, given);
            }
        }
    }

    fn bash_starts_as_before(files: &[(&str, &str)], given: &[(&str, &str)]) {
        let person = Person::with(files);
        for flag in ["-lc", "-c"] {
            person.starts_as_before("bash", flag, BASH_SAYS, given);
        }
    }

    #[test]
    fn a_shell_without_startup_files_only_gets_another_path() {
        zsh_starts_as_before(&[], &[]);
        bash_starts_as_before(&[], &[]);
    }

    #[test]
    fn every_startup_file_is_read_in_its_turn() {
        let all = [".zshenv", ".zprofile", ".zshrc", ".zlogin"];
        zsh_starts_as_before(&all.map(|file| (file, "its=here")), &[]);
        let all = [".bash_profile", ".bashrc", ".profile"];
        bash_starts_as_before(&all.map(|file| (file, "its=here")), &[]);
    }

    #[test]
    fn zsh_finds_its_files_wherever_they_were_moved() {
        for moves in [
            "ZDOTDIR=$HOME/dot",
            "export ZDOTDIR=$HOME/dot",
            "setopt all_export; ZDOTDIR=$HOME/dot",
            "typeset -r ZDOTDIR=$HOME/dot",
            "typeset -rx ZDOTDIR=$HOME/dot",
        ] {
            let files = [
                (".zshenv", moves),
                (".zprofile", ""),
                ("dot/.zprofile", ""),
                ("dot/.zlogin", ""),
                ("dot/.zshenv", ""),
            ];
            zsh_starts_as_before(&files, &[]);
            zsh_starts_as_before(&files, &[("ZDOTDIR", "dot")]);
        }
        let files = [
            (".zprofile", "ZDOTDIR=$HOME/dot"),
            (".zlogin", ""),
            ("dot/.zlogin", "unset ZDOTDIR"),
        ];
        zsh_starts_as_before(&files, &[]);
    }

    #[test]
    fn options_that_a_startup_file_sets_change_nothing() {
        let options = "setopt err_exit no_unset ksh_arrays sh_word_split no_nomatch";
        for sets in [
            options,
            "emulate sh -c 'its=here'",
            "unsetopt rcs",
            "return 3",
        ] {
            for file in [".zshenv", ".zprofile"] {
                let mut files = [(".zshenv", ""), (".zprofile", ""), (".zlogin", "")];
                let its = files.iter_mut().find(|(name, _)| *name == file);
                its.unwrap().1 = sets;
                zsh_starts_as_before(&files, &[]);
            }
        }
        for sets in ["set -eu", "return 3"] {
            bash_starts_as_before(&[(".bash_profile", sets)], &[]);
        }
    }

    #[test]
    fn bash_still_reads_the_file_that_somebody_gave_it() {
        let files = [(".bash_profile", "export ZDOTDIR=$HOME/dot"), ("own", "")];
        for given in ["$HOME/own", "own", "nowhere", ""] {
            bash_starts_as_before(&files, &[("BASH_ENV", given), ("ZDOTDIR", "elsewhere")]);
        }
        zsh_starts_as_before(&[(".zshenv", "")], &[("BASH_ENV", "own")]);
    }

    #[test]
    fn whoever_uses_these_variables_keeps_them() {
        let all = meh_testing::Folder::new();
        let folder = all.join("bin");
        let given = |name: &str| match name {
            "HOME" => Some(all.join("home").display().to_string()),
            _ => None,
        };
        let finds = || puts_it_first(&folder, &all.join("etc"), given).len();
        assert_eq!(finds(), 0, "it isn't laid out");
        lay_out(&folder).unwrap();
        assert_eq!(finds(), 2);
        for (file, says, expected) in [
            ("etc/zshenv", "ZDOTDIR=${ZDOTDIR:-~/.config/zsh}", 0),
            ("etc/zsh/zshenv", "export ZDOTDIR=~/.config/zsh", 0),
            ("etc/profile.d/modules.sh", "export BASH_ENV=/modules", 0),
            ("home/.bash_profile", "BASH_ENV=${BASH_ENV:-~/.env}", 0),
            ("home/.profile", ": \"${ZDOTDIR:=~/.config/zsh}\"", 0),
            ("home/.profile", "export ZDOTDIR=~/.config/zsh", 2),
            ("home/.zshenv", "ZDOTDIR=${ZDOTDIR:-~/.config/zsh}", 2),
        ] {
            let its = all.join(file);
            fs::create_dir_all(its.parent().unwrap()).unwrap();
            fs::write(&its, says).unwrap();
            assert_eq!(finds(), expected, "{file}: {says}");
            fs::remove_file(its).unwrap();
        }
    }
}
