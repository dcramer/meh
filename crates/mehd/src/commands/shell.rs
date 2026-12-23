use super::stand_in::places;
use crate::{processes::Environment, search_path::found_in};
use portable_pty::CommandBuilder;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const LEADS_TO_OURS: &str = "ZDOTDIR";
const FOR_ZSH: &str = "\
if [[ $ZSH_EXECUTION_STRING == *SNAPSHOT_FILE=* && -f $HOME/.zshrc ]]; then
  source() {
    if [[ $1 -ef $HOME/.zshrc ]]; then unfunction source; else builtin source \"$@\"; fi
  }
fi
[[ ! -o login ]] || setopt no_global_rcs
";

const LEAVES_IT_OUT: &str = "BASH_FUNC_source%%=() { \
    if [ \"$1\" -ef \"$HOME/.bashrc\" ]; then unset -f source; else builtin source \"$@\"; fi; }";

fn for_bash(bash: &str) -> String {
    format!(
        "#!/bin/sh
case \"$*\" in
  *SNAPSHOT_FILE=*)
    [ ! -f \"$HOME/.bashrc\" ] || exec env '{LEAVES_IT_OUT}' {bash} --noprofile --norc \"$@\" ;;
esac
exec {bash} --noprofile --norc \"$@\"
"
    )
}

pub fn is_left_out_in(environment: &Environment) -> bool {
    environment.contains_key(LEADS_TO_OURS)
}

pub fn a_persons_own() -> PathBuf {
    CommandBuilder::new_default_prog().get_shell().into()
}

pub fn without_a_persons_setup(
    folder: &Path,
    theirs: &Path,
    path: Option<&str>,
) -> io::Result<Environment> {
    fs::create_dir_all(folder)?;
    let bash = path.and_then(|path| found_in(path, "bash"));
    let bash = bash.unwrap_or_else(|| "/bin/bash".into());
    let text = |path: &Path| path.display().to_string();
    let bash = text(&bash);
    let bash = shlex::try_quote(&bash).map_err(io::Error::other)?;
    let stand_in = folder.join("bash");
    places(&folder.join(".zshenv"), FOR_ZSH, 0o644)?;
    places(&stand_in, &for_bash(&bash), 0o755)?;
    let is_zsh = theirs.file_name().is_some_and(|name| name == "zsh");
    let shell = if is_zsh { theirs } else { &stand_in };
    Ok(Environment::from([
        ("SHELL".to_owned(), text(shell)),
        (LEADS_TO_OURS.to_owned(), text(folder)),
        ("BASH_ENV".to_owned(), String::new()),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const STARTUP_FILES: [&str; 6] = [
        ".zshenv",
        ".zprofile",
        ".zshrc",
        ".bash_profile",
        ".bashrc",
        ".profile",
    ];

    #[test]
    fn a_shell_starts_without_what_a_person_set_up_for_themselves() {
        let home = meh_testing::Folder::new();
        for file in STARTUP_FILES {
            fs::write(home.join(file), "export THEIRS=leaks\nhelper() { :; }\n").unwrap();
        }
        fs::write(home.join("other"), "MINE=kept\n").unwrap();
        let path = std::env::var("PATH").unwrap();
        let installed = ["bash", "zsh"].map(|name| found_in(&path, name));
        let installed: Vec<_> = installed.into_iter().flatten().collect();
        assert!(!installed.is_empty());
        for theirs in installed {
            let set = without_a_persons_setup(&home.join("ours"), &theirs, Some(&path)).unwrap();
            let says = |how: &[&str], command: &str| {
                let mut shell = Command::new(&set["SHELL"]);
                shell.env_clear().envs(&set).env("PATH", &path);
                shell.env("HOME", home.join("")).args(how).arg(command);
                let output = shell.output().unwrap();
                let said = String::from_utf8(output.stdout.clone()).unwrap();
                assert!(output.status.success(), "{theirs:?} {how:?}: {output:?}");
                said
            };
            let looks = "command -v helper; echo \"${THEIRS:-nothing}\"";
            let its_snapshot = format!(
                "SNAPSHOT_FILE=/tmp/x; source \"$HOME/{}\"; source \"$HOME/other\"; \
                 echo \"$MINE\"; {looks}; true",
                if theirs.ends_with("zsh") {
                    ".zshrc"
                } else {
                    ".bashrc"
                }
            );
            for how in [&["-c"][..], &["-l", "-c"], &["-c", "-l"]] {
                assert_eq!(says(how, looks), "nothing\n", "{theirs:?} {how:?}");
                assert_eq!(
                    says(how, &its_snapshot),
                    "kept\nnothing\n",
                    "{theirs:?} {how:?}"
                );
            }
            let nested = format!("bash -c '{looks}'");
            assert_eq!(says(&["-c"], &nested), "nothing\n", "{theirs:?}");
            let asked_for = "source \"$HOME/.bashrc\"; echo \"$THEIRS\"";
            assert_eq!(says(&["-c"], asked_for), "leaks\n", "an agent may read it");
        }
    }
}
