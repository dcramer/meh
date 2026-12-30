mod budget;
mod shell;

use budget::Budget;
use shell::{Command, read};
use std::ops::ControlFlow::{self, Break, Continue};

const MOST: usize = 20;
const LONGEST_COMMAND: usize = 24;
const HASH: usize = 16;

const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "dash", "ksh"];

const PREPARES: [&str; 45] = [
    ".", ":", "[", "[[", "alias", "break", "cd", "chmod", "continue", "cp", "date", "declare",
    "echo", "eval", "exit", "export", "false", "ln", "local", "mkdir", "mv", "popd", "printf",
    "pushd", "pwd", "read", "readonly", "return", "rm", "set", "shift", "shopt", "source", "test",
    "touch", "trap", "true", "type", "typeset", "ulimit", "umask", "unset", "wait", "which",
    "whoami",
];

const HIDES_WHAT_RAN: [&str; 7] = ["[", "[[", "eval", "test", "trap", "type", "which"];

const ONLY_CUTS: [&str; 12] = [
    "cat", "cut", "egrep", "fgrep", "grep", "rg", "sort", "tail", "tee", "tr", "uniq", "wc",
];
const STOPS_EARLY: [&str; 2] = ["--quiet", "--max-count"];

type Options = &'static [&'static str];

struct Wrapper {
    name: &'static str,
    with_a_value: Options,
    alone: Options,
}

const fn wraps(name: &'static str, with_a_value: Options, alone: Options) -> Wrapper {
    Wrapper {
        name,
        with_a_value,
        alone,
    }
}

const WRAPPERS: [Wrapper; 16] = [
    wraps("bunx", &["-p", "--package"], &["--bun"]),
    wraps("caffeinate", &["-t", "-w"], &["-d", "-i", "-m", "-s", "-u"]),
    wraps("command", &[], &["-p"]),
    wraps("doas", &["-u"], &["-n"]),
    wraps(
        "env",
        &["-u", "--unset", "-C", "--chdir"],
        &["-", "-i", "--ignore-environment"],
    ),
    wraps("exec", &["-a"], &["-c", "-l"]),
    wraps("nice", &["-n", "--adjustment"], &[]),
    wraps("nohup", &[], &[]),
    wraps(
        "npx",
        &["-p", "--package"],
        &["-y", "--yes", "--no-install", "--no"],
    ),
    wraps("setsid", &[], &["-c", "-f", "-w", "--fork", "--wait"]),
    wraps("stdbuf", &["-i", "-o", "-e"], &[]),
    wraps(
        "sudo",
        &["-u", "-g", "-C", "-D", "-h", "-p", "--user", "--group"],
        &[
            "-E",
            "-H",
            "-n",
            "-S",
            "-b",
            "-k",
            "--preserve-env",
            "--non-interactive",
        ],
    ),
    wraps("time", &["-f", "-o"], &["-p", "-v", "-l", "-a"]),
    wraps(
        "timeout",
        &["-s", "--signal", "-k", "--kill-after"],
        &["-v", "--verbose", "--foreground", "--preserve-status"],
    ),
    wraps(
        "uvx",
        &["--from", "--with", "-p", "--python"],
        &["-q", "--quiet"],
    ),
    wraps(
        "xargs",
        &["-I", "-n", "-P", "-L", "-d", "-a", "-s", "-E"],
        &["-0", "-r", "-t", "-x", "--null", "--no-run-if-empty"],
    ),
];

const RUNS_ANOTHER: [(&str, &str); 11] = [
    ("bun", "x"),
    ("bundle", "exec"),
    ("mise", "exec"),
    ("mise", "x"),
    ("npm", "exec"),
    ("pdm", "run"),
    ("pnpm", "dlx"),
    ("pnpm", "exec"),
    ("poetry", "run"),
    ("uv", "run"),
    ("yarn", "dlx"),
];

struct HasCommands {
    name: &'static str,
    with_a_value: Options,
    alone: Options,
    has_more: Options,
}

const fn has(
    name: &'static str,
    with_a_value: Options,
    alone: Options,
    has_more: Options,
) -> HasCommands {
    HasCommands {
        name,
        with_a_value,
        alone,
        has_more,
    }
}

const ANY: Options = &["*"];
const COMPOSE: Options = &[
    "compose",
    "buildx",
    "container",
    "image",
    "network",
    "volume",
];
const OF_DOCKER: Options = &[
    "-H",
    "-c",
    "-f",
    "-l",
    "-p",
    "--config",
    "--context",
    "--env-file",
    "--file",
    "--profile",
    "--project-directory",
    "--project-name",
];
const DOCKER_ALONE: Options = &["-D", "--debug", "--all-resources", "--compatibility"];
const OF_KUBERNETES: Options = &[
    "-n",
    "--context",
    "--kube-context",
    "--kubeconfig",
    "--namespace",
];
const OF_GITHUB: Options = &[
    "alias",
    "attestation",
    "auth",
    "cache",
    "codespace",
    "config",
    "extension",
    "gist",
    "gpg-key",
    "issue",
    "label",
    "org",
    "pr",
    "project",
    "release",
    "repo",
    "ruleset",
    "run",
    "search",
    "secret",
    "ssh-key",
    "variable",
    "workflow",
];
const OF_GITLAB: Options = &[
    "auth", "ci", "config", "issue", "label", "mr", "release", "repo", "schedule", "snippet",
    "ssh-key", "variable",
];
const RUN: Options = &["run", "run-script"];
const QUIET: Options = &["-q", "-v", "--quiet", "--verbose"];
const OF_NPM: Options = &[
    "-s",
    "-r",
    "--silent",
    "--if-present",
    "--recursive",
    "--workspaces",
    "--yes",
    "-y",
];
const OF_CARGO: Options = &[
    "-q",
    "-v",
    "-vv",
    "--quiet",
    "--verbose",
    "--locked",
    "--offline",
    "--frozen",
];
const OF_GIT: Options = &[
    "-P",
    "-p",
    "--bare",
    "--literal-pathspecs",
    "--no-optional-locks",
    "--no-pager",
    "--no-replace-objects",
    "--paginate",
];
const OF_GRADLE: Options = &[
    "-q",
    "-i",
    "-s",
    "--console",
    "--daemon",
    "--info",
    "--no-daemon",
    "--offline",
    "--parallel",
    "--quiet",
    "--stacktrace",
];
const OF_SYSTEMD: Options = &[
    "-q",
    "-l",
    "-a",
    "--all",
    "--full",
    "--no-pager",
    "--now",
    "--quiet",
    "--system",
    "--user",
];
const OF_MAKE: Options = &["-B", "-j", "-k", "-n", "-s", "--jobs", "--silent"];
const OF_MAVEN: Options = &["-B", "-U", "-o", "-q", "-ntp"];
const OF_UV: Options = &[
    "-q",
    "-v",
    "--all-extras",
    "--dev",
    "--frozen",
    "--isolated",
    "--locked",
    "--no-dev",
    "--no-project",
    "--no-sync",
    "--offline",
    "--quiet",
];
const FOR_ANOTHER: Options = &[
    "--cd",
    "--extra",
    "--group",
    "--package",
    "--python",
    "--with",
    "-C",
    "-p",
];

const HAVE_COMMANDS: [HasCommands; 52] = [
    has("apt", &["-o"], &["-q", "-qq", "-y", "--yes"], &[]),
    has("apt-get", &["-o"], &["-q", "-qq", "-y", "--yes"], &[]),
    has(
        "aws",
        &["--profile", "--region", "--output"],
        &["--no-cli-pager"],
        ANY,
    ),
    has("az", &[], &[], ANY),
    has("bazel", &[], &[], &[]),
    has("brew", &[], QUIET, &["services", "bundle"]),
    has("bun", &["--cwd"], &["--bun", "--silent"], RUN),
    has("bundle", &[], &[], &[]),
    has(
        "cargo",
        &["-C", "-Z", "--color", "--config", "--manifest-path"],
        OF_CARGO,
        &[],
    ),
    has("composer", &["-d"], &["-n", "-q"], RUN),
    has("conda", &[], &[], &["env"]),
    has("dart", &[], &[], &["pub"]),
    has("deno", &[], &["-q", "--quiet"], &["task"]),
    has("docker", OF_DOCKER, DOCKER_ALONE, COMPOSE),
    has("docker-compose", OF_DOCKER, DOCKER_ALONE, &[]),
    has("dnf", &[], &["-q", "-y"], &[]),
    has("dotnet", &[], &[], &[]),
    has("flutter", &["-d"], &[], &["pub"]),
    has("gcloud", &["--project"], &["-q", "--quiet"], ANY),
    has("gh", &["-R", "--repo"], &[], OF_GITHUB),
    has(
        "git",
        &["-C", "-c", "--git-dir", "--namespace", "--work-tree"],
        OF_GIT,
        &["worktree", "stash"],
    ),
    has("glab", &["-R", "--repo"], &[], OF_GITLAB),
    has("go", &["-C"], &[], &["mod"]),
    has("gradle", &["-p", "--project-dir"], OF_GRADLE, &[]),
    has("gradlew", &["-p", "--project-dir"], OF_GRADLE, &[]),
    has("helm", OF_KUBERNETES, &["--debug"], &["repo"]),
    has(
        "just",
        &["-f", "-d", "--justfile", "--working-directory"],
        &["-q", "--quiet"],
        &[],
    ),
    has("kubectl", OF_KUBERNETES, &[], &["rollout", "config"]),
    has("launchctl", &[], &[], &[]),
    has("make", &["-C", "-f", "-I", "-o"], OF_MAKE, &[]),
    has("mise", &["-C", "--cd"], &["-q", "-y"], RUN),
    has("mix", &[], &[], &[]),
    has("mvn", &["-f", "-pl", "-P"], OF_MAVEN, &[]),
    has("nix", &[], &[], &["flake"]),
    has("npm", &["-C", "-w", "--prefix", "--workspace"], OF_NPM, RUN),
    has("nx", &[], &[], RUN),
    has("pdm", &["-p"], &[], &[]),
    has("pip", &[], &["-q", "--quiet"], &[]),
    has("pip3", &[], &["-q", "--quiet"], &[]),
    has("pnpm", &["-C", "-F", "--dir", "--filter"], OF_NPM, RUN),
    has("podman", OF_DOCKER, DOCKER_ALONE, COMPOSE),
    has("poetry", &["-C", "-P"], &["-n", "-q"], &[]),
    has("rails", &[], &[], &[]),
    has("rake", &["-f"], &[], &[]),
    has("rustup", &[], QUIET, &["target", "toolchain", "component"]),
    has("swift", &[], &[], &["package"]),
    has("systemctl", &["-H", "-M", "-n", "-t"], OF_SYSTEMD, &[]),
    has("terraform", &[], &[], &["state", "workspace"]),
    has("tofu", &[], &[], &["state", "workspace"]),
    has("turbo", &["--filter", "-F"], &[], RUN),
    has("uv", &["--directory", "--project"], OF_UV, &["pip", "tool"]),
    has(
        "yarn",
        &["--cwd"],
        &["-s", "--silent"],
        &["run", "workspace"],
    ),
];

const OF_A_SHELL: Options = &["--login", "--noprofile", "--norc", "--posix", "--verbose"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ran {
    pub(super) program: String,
    pub(super) name: String,
}

impl Ran {
    fn only(program: &str) -> Self {
        Self {
            program: base(program).to_owned(),
            name: shown(program).to_owned(),
        }
    }

    fn prepares(&self) -> bool {
        PREPARES.contains(&self.name.as_str())
    }
}

#[derive(Default)]
pub(super) struct Commands {
    pub(super) each: Vec<Ran>,
    pub(super) count: Option<u64>,
}

pub(super) fn commands_in(script: &str) -> Commands {
    let mut budget = Budget::for_one_script();
    let mut all = found_in(script, &mut budget);
    if budget.is_spent() {
        return Commands::default();
    }
    if all.iter().any(|ran| !ran.prepares()) {
        all.retain(|ran| !ran.prepares());
    }
    let is_understood = !budget.missed_something();
    let count = is_understood.then_some(all.len() as u64);
    let mut each: Vec<Ran> = vec![];
    for ran in all {
        if each.len() < MOST && !each.contains(&ran) {
            each.push(ran);
        }
    }
    Commands { each, count }
}

fn found_in(script: &str, budget: &mut Budget) -> Vec<Ran> {
    let found = budget.deeper(|budget| {
        let pipes = read(script, budget).unwrap_or_else(|| {
            budget.misses();
            vec![]
        });
        let pipes = pipes.into_iter();
        pipes.flat_map(|pipe| of_a_pipe(&pipe, budget)).collect()
    });
    found.unwrap_or_default()
}

fn of_a_pipe(pipe: &[Command], budget: &mut Budget) -> Vec<Ran> {
    let mut all = vec![];
    let mut later = pipe.iter();
    for command in later.by_ref() {
        let mut its = ran(&command.words, budget);
        let hides = |ran: &Ran| HIDES_WHAT_RAN.contains(&ran.name.as_str());
        if its.iter().any(hides) {
            budget.misses();
        }
        let inside = command.inside.iter();
        let inside: Vec<_> = inside.flat_map(|script| found_in(script, budget)).collect();
        if its.iter().all(Ran::prepares) {
            its.extend(inside);
        } else if inside.iter().any(|ran| !ran.prepares()) {
            budget.misses();
        }
        let does_something = its.iter().any(|ran| !ran.prepares());
        all.append(&mut its);
        if does_something {
            break;
        }
    }
    if !later.all(only_cuts) {
        budget.misses();
    }
    all
}

fn only_cuts(command: &Command) -> bool {
    let Some((program, rest)) = command.words.split_first() else {
        return false;
    };
    let stops_early = |word: &String| {
        let is_short = word.starts_with('-') && !word.starts_with("--");
        is_short && word.contains(['q', 'm']) || STOPS_EARLY.iter().any(|it| word.starts_with(it))
    };
    let searches = ["egrep", "fgrep", "grep", "rg"].contains(&program.as_str());
    command.inside.is_empty()
        && ONLY_CUTS.contains(&program.as_str())
        && !(searches && rest.iter().any(stops_early))
}

fn ran(words: &[String], budget: &mut Budget) -> Vec<Ran> {
    let (mut words, mut otherwise) = (words, vec![]);
    loop {
        match unwrapped(words, budget) {
            Break(found) if found.is_empty() => return otherwise,
            Break(found) => return found,
            Continue((inner, only)) => {
                words = inner;
                otherwise = only.into_iter().collect();
            }
        }
    }
}

type Inner<'a> = (&'a [String], Option<Ran>);

fn unwrapped<'a>(words: &'a [String], budget: &mut Budget) -> ControlFlow<Vec<Ran>, Inner<'a>> {
    let is_set = |word: &String| is_an_assignment(word);
    let start = words.iter().take_while(|word| is_set(word)).count();
    let Some((program, rest)) = words[start..].split_first() else {
        return Break(vec![]);
    };
    let name = base(program);
    if !is_readable(name) {
        budget.misses();
        return Break(vec![]);
    }
    if name == "xargs" {
        budget.misses();
    }
    if name == "command" && rest.first().is_some_and(|it| it == "-v" || it == "-V") {
        return Break(vec![Ran::only("which")]);
    }
    if let Some(wrapper) = WRAPPERS.iter().find(|it| it.name == name) {
        return match after_options(rest, wrapper.with_a_value, wrapper.alone) {
            None | Some([]) => Break(vec![Ran::only(program)]),
            Some(inner) => Continue((inner, None)),
        };
    }
    if SHELLS.contains(&name) {
        return Break(in_a_shell(program, rest, budget));
    }
    if name.starts_with("python")
        && let Some(at) = rest
            .iter()
            .position(|word| !word.starts_with('-') || word == "-m")
        && rest[at] == "-m"
    {
        return Continue((&rest[at + 1..], None));
    }
    with_its_command(program, rest)
}

fn in_a_shell(program: &str, rest: &[String], budget: &mut Budget) -> Vec<Ran> {
    let mut at = 0;
    while let Some(word) = rest.get(at) {
        match word.strip_prefix('-') {
            Some("o" | "O") => at += 2,
            Some(_) if OF_A_SHELL.contains(&word.as_str()) => at += 1,
            Some(flags) if flags.bytes().all(|b| b.is_ascii_lowercase()) => {
                if flags.contains('c') {
                    let Some(script) = rest.get(at + 1) else {
                        break;
                    };
                    return found_in(script, budget);
                }
                at += 1;
            }
            Some(_) => break,
            None if is_readable(base(word)) => return vec![Ran::only(word)],
            None => {
                budget.misses();
                return vec![];
            }
        }
    }
    budget.misses();
    vec![Ran::only(program)]
}

fn with_its_command<'a>(program: &str, rest: &'a [String]) -> ControlFlow<Vec<Ran>, Inner<'a>> {
    let name = base(program);
    let mut ran_it = Ran::only(program);
    let Some(known) = HAVE_COMMANDS.iter().find(|it| it.name == name) else {
        let is_a_script = program.starts_with("./");
        let has_one = |word: &&String| is_a_script && is_a_command(word);
        if let Some(command) = rest.first().filter(has_one) {
            ran_it.name = format!("{} {command}", ran_it.name);
        }
        return Break(vec![ran_it]);
    };
    let after = |words| after_options(words, known.with_a_value, known.alone);
    let first = after(rest).and_then(<[String]>::split_first);
    let Some((command, rest)) = first.filter(|(command, _)| is_a_command(command)) else {
        return Break(vec![ran_it]);
    };
    ran_it.name = format!("{} {command}", ran_it.name);
    if RUNS_ANOTHER.contains(&(name, command)) {
        return match after_options(rest, FOR_ANOTHER, known.alone) {
            None | Some([]) => Break(vec![ran_it]),
            Some(inner) => Continue((inner, Some(ran_it))),
        };
    }
    let has_more = known.has_more == ANY || known.has_more.contains(&command.as_str());
    let more = after(rest).and_then(<[String]>::first);
    if let Some(more) = more.filter(|more| has_more && is_a_command(more)) {
        ran_it.name = format!("{} {more}", ran_it.name);
    }
    Break(vec![ran_it])
}

fn after_options<'a>(
    words: &'a [String],
    with_a_value: &[&str],
    alone: &[&str],
) -> Option<&'a [String]> {
    let mut at = 0;
    while let Some(word) = words.get(at) {
        at += 1;
        if word == "--" {
            break;
        }
        if with_a_value.contains(&word.as_str()) {
            at += 1;
        } else if !(alone.contains(&word.as_str())
            || is_an_assignment(word)
            || is_an_amount(word)
            || word.starts_with('+')
            || has_its_value(word, with_a_value))
        {
            if word.starts_with('-') {
                return None;
            }
            at -= 1;
            break;
        }
    }
    Some(words.get(at..).unwrap_or_default())
}

fn has_its_value(word: &str, with_a_value: &[&str]) -> bool {
    if word.starts_with("--") {
        return word.contains('=');
    }
    let Some((option, value)) = word.split_at_checked(2) else {
        return false;
    };
    let is_a_number = value.bytes().all(|b| b.is_ascii_digit());
    option.starts_with('-') && !value.is_empty() && (is_a_number || with_a_value.contains(&option))
}

fn is_an_amount(word: &str) -> bool {
    let amount = word.strip_suffix(['s', 'm', 'h', 'd']).unwrap_or(word);
    amount.starts_with(|c: char| c.is_ascii_digit())
        && amount.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn is_an_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let name = name.strip_suffix('+').unwrap_or(name);
    let is_a_name = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    is_a_name && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
}

fn is_a_command(word: &str) -> bool {
    word.len() <= LONGEST_COMMAND
        && word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-:".contains(&b))
}

fn is_readable(name: &str) -> bool {
    let is_plain = |c: char| c.is_alphanumeric() || "._-+".contains(c);
    let is_short = !name.is_empty() && name.len() <= 60;
    PREPARES.contains(&name) || is_short && name.chars().all(is_plain)
}

fn base(program: &str) -> &str {
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = name.strip_suffix(".exe").unwrap_or(name);
    match name.rsplit_once('-') {
        Some((name, hash)) if hash.len() == HASH && is_hex(hash) => name,
        _ => name,
    }
}

fn is_hex(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn shown(program: &str) -> &str {
    let is_beside = program
        .strip_prefix("./")
        .is_some_and(|name| !name.contains('/'));
    if is_beside { program } else { base(program) }
}

#[cfg(test)]
mod tests;
