use meh_proto::excerpt;
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
};

const MAX_LOG_FILES: usize = 8;
const KEYWORDS: [&str; 10] = [
    "{", "}", "!", "do", "done", "then", "else", "elif", "if", "fi",
];
const WRAPPERS: [&str; 8] = [
    "command", "env", "exec", "nice", "nohup", "taskset", "time", "timeout",
];
const SUPPORTING_PROGRAMS: [&str; 59] = [
    ".", ":", "[", "[[", "awk", "break", "case", "cat", "cd", "chmod", "continue", "cp", "cut",
    "date", "echo", "esac", "exit", "export", "false", "find", "for", "function", "grep", "head",
    "jq", "kill", "ln", "local", "ls", "mkdir", "mktemp", "mv", "nproc", "pgrep", "pkill",
    "printf", "pwd", "read", "return", "rm", "rmdir", "sed", "set", "shift", "sleep", "sort",
    "source", "tail", "test", "touch", "trap", "true", "uniq", "unset", "until", "uptime", "wait",
    "wc", "while",
];

#[derive(Debug)]
struct Word {
    range: Range<usize>,
    value: Option<String>,
}

#[derive(Debug, Default)]
struct Command {
    words: Vec<Word>,
    stdout_files: Vec<Word>,
    before_redirect: Option<usize>,
}

pub fn command_title(script: &str) -> Option<String> {
    let line = excerpt::line(main_command(script).unwrap_or(script))?;
    Some(line.trim_end_matches(['\\', ' ']).to_owned())
}

fn main_command(script: &str) -> Option<&str> {
    let steps = parse(script, &HashMap::new());
    let commands = steps.iter().filter_map(|step| match step {
        Step::Command(command) if !command.is_supporting(script) => Some(command),
        _ => None,
    });
    let commands: Vec<_> = commands.collect();
    let logs = commands.iter().find(|it| !it.stdout_files.is_empty());
    logs.or(commands.first())?.source(script)
}

pub fn log_files(script: &str, folder: &Path, home: &Path) -> Vec<PathBuf> {
    let mut variables = HashMap::new();
    variables.insert("HOME".to_owned(), home.display().to_string());
    variables.insert("PWD".to_owned(), folder.display().to_string());
    let mut folders = vec![folder.to_owned()];
    let mut files: Vec<PathBuf> = vec![];
    for step in parse(script, &variables) {
        let command = match step {
            Step::Opens => {
                folders.extend(folders.last().cloned());
                continue;
            }
            Step::Closes => {
                if folders.len() > 1 {
                    folders.pop();
                }
                continue;
            }
            Step::Command(command) => command,
        };
        let Some(folder) = folders.last_mut() else {
            continue;
        };
        for path in command.log_paths(script) {
            let path = folder.join(path);
            files.retain(|it| *it != path);
            files.push(path);
        }
        if let [cd, to, ..] = command.program(script)
            && &script[cd.range.clone()] == "cd"
            && let Some(to) = &to.value
        {
            *folder = folder.join(to);
        }
    }
    files.split_off(files.len().saturating_sub(MAX_LOG_FILES))
}

impl Command {
    fn program(&self, script: &str) -> &[Word] {
        let mut words = self.words.as_slice();
        while let [first, rest @ ..] = words {
            let text = &script[first.range.clone()];
            if WRAPPERS.contains(&text) {
                let is_setting = |word: &&Word| {
                    script[word.range.clone()].starts_with(|c: char| c == '-' || c.is_ascii_digit())
                };
                words = &rest[rest.iter().take_while(is_setting).count()..];
            } else if KEYWORDS.contains(&text) || assignment(text).is_some() {
                words = rest;
            } else {
                break;
            }
        }
        words
    }

    fn is_supporting(&self, script: &str) -> bool {
        let mut words = self.program(script).iter();
        let mut next = || words.next().map(|word| &script[word.range.clone()]);
        let Some(program) = next() else {
            return true;
        };
        let looks_up = |pair: &[Word]| {
            let [name, option] = pair else { return false };
            let texts = [name, option].map(|word| &script[word.range.clone()]);
            matches!(texts, ["command", "-v" | "-V"])
        };
        SUPPORTING_PROGRAMS.contains(&program)
            || (program == "git" && next() == Some("add"))
            || self.words.windows(2).any(looks_up)
    }

    fn source<'a>(&self, script: &'a str) -> Option<&'a str> {
        let words = self.program(script);
        let start = words.first()?.range.start;
        let before = self.before_redirect.unwrap_or(usize::MAX);
        let mut shown = words.iter().filter(|word| word.range.end <= before);
        Some(&script[start..shown.next_back()?.range.end])
    }

    fn log_paths<'a>(&'a self, script: &str) -> Vec<&'a str> {
        let program = self.program(script);
        let name = program.first().map(|word| &script[word.range.clone()]);
        let words: Vec<_> = match name {
            Some("tee") => program[1..].iter().collect(),
            Some(_) if self.is_supporting(script) => vec![],
            _ => self.stdout_files.iter().collect(),
        };
        let paths = words.into_iter().filter_map(|word| word.value.as_deref());
        paths
            .filter(|path| !path.is_empty() && !path.starts_with('-'))
            .collect()
    }
}

enum Step {
    Command(Command),
    Opens,
    Closes,
}

fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    let is_name = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
    is_name.then_some((name, value))
}

fn parse(script: &str, variables: &HashMap<String, String>) -> Vec<Step> {
    let mut parser = Parser {
        script,
        at: 0,
        variables: variables.clone(),
        steps: vec![],
        command: Command::default(),
        heredocs: vec![],
    };
    let _ = parser.run();
    parser.steps
}

struct Parser<'a> {
    script: &'a str,
    at: usize,
    variables: HashMap<String, String>,
    steps: Vec<Step>,
    command: Command,
    heredocs: Vec<String>,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.script[self.at..]
    }

    fn take(&mut self, text: &str) -> bool {
        let is_next = self.rest().starts_with(text);
        if is_next {
            self.at += text.len();
        }
        is_next
    }

    fn skip_spaces(&mut self) {
        loop {
            let rest = self.rest();
            self.at += rest.len() - rest.trim_start_matches([' ', '\t', '\r']).len();
            if !self.take("\\\n") {
                return;
            }
        }
    }

    fn run(&mut self) -> Option<()> {
        loop {
            self.skip_spaces();
            let Some(next) = self.rest().chars().next() else {
                self.end_command();
                return Some(());
            };
            match next {
                '#' => self.at += self.rest().find('\n').unwrap_or(self.rest().len()),
                '\n' => {
                    self.at += 1;
                    self.end_command();
                    self.skip_heredocs();
                }
                ';' | '|' => {
                    self.at += 1;
                    self.end_command();
                }
                '&' if !self.rest().starts_with("&>") => {
                    self.at += 1;
                    self.end_command();
                }
                '(' if self.rest().starts_with("((") || self.is_after_equals_sign() => {
                    self.at += 1;
                    self.skip_substitution()?;
                }
                '(' => {
                    self.at += 1;
                    self.command = Command::default();
                    self.steps.push(Step::Opens);
                }
                ')' => {
                    self.at += 1;
                    self.end_command();
                    self.steps.push(Step::Closes);
                }
                _ if self.redirect()? => {}
                _ => {
                    let word = self.word()?;
                    self.command.words.push(word);
                }
            }
        }
    }

    fn is_after_equals_sign(&self) -> bool {
        let last = self.command.words.last();
        last.is_some_and(|word| word.range.end == self.at) && self.script[..self.at].ends_with('=')
    }

    fn end_command(&mut self) {
        let command = std::mem::take(&mut self.command);
        if command.words.is_empty() && command.stdout_files.is_empty() {
            return;
        }
        let set_here = command.words.iter().map_while(|word| {
            let (name, _) = assignment(&self.script[word.range.clone()])?;
            let value = word.value.as_deref().and_then(assignment);
            Some((name.to_owned(), value.map(|(_, value)| value.to_owned())))
        });
        let set_here: Vec<_> = set_here.collect();
        if set_here.len() == command.words.len() {
            for (name, value) in set_here {
                match value {
                    Some(value) => drop(self.variables.insert(name, value)),
                    None => drop(self.variables.remove(&name)),
                }
            }
        }
        self.steps.push(Step::Command(command));
    }

    fn skip_heredocs(&mut self) {
        for delimiter in std::mem::take(&mut self.heredocs) {
            while !self.rest().is_empty() {
                let line = self.rest().split_inclusive('\n').next().unwrap_or_default();
                self.at += line.len();
                if line.trim() == delimiter {
                    break;
                }
            }
        }
    }

    fn redirect(&mut self) -> Option<bool> {
        let start = self.at;
        let rest = self.rest();
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let descriptor = &rest[..digits];
        self.at += digits;
        let is_both = digits == 0 && self.take("&");
        if !self.rest().starts_with(['<', '>']) {
            self.at = start;
            return Some(false);
        }
        self.command.before_redirect.get_or_insert(start);
        if self.take("<") {
            let is_heredoc = !self.rest().starts_with("<<") && self.take("<");
            let _ = self.take("<<") || self.take("&") || (is_heredoc && self.take("-"));
            self.skip_spaces();
            let word = self.word()?;
            if is_heredoc {
                self.heredocs.push(word.value?);
            }
            return Some(true);
        }
        self.at += 1;
        let _ = self.take(">") || self.take("|");
        let is_copy = self.take("&");
        self.skip_spaces();
        let word = self.word()?;
        let is_device = word
            .value
            .as_ref()
            .is_some_and(|it| it.starts_with("/dev/"));
        if (is_both || matches!(descriptor, "" | "1")) && !is_copy && !is_device {
            self.command.stdout_files.push(word);
        }
        Some(true)
    }

    fn word(&mut self) -> Option<Word> {
        let start = self.at;
        let mut value = Some(String::new());
        if self.rest().starts_with("~/") {
            self.at += 1;
            value = self.variables.get("HOME").cloned();
        }
        while let Some(next) = self.rest().chars().next() {
            match next {
                ' ' | '\t' | '\r' | '\n' | ';' | '|' | '&' | '(' | ')' | '<' | '>' => break,
                '\'' => {
                    self.at += 1;
                    let end = self.rest().find('\'')?;
                    push(&mut value, Some(&self.rest()[..end]));
                    self.at += end + 1;
                }
                '"' => {
                    self.at += 1;
                    self.double_quoted(&mut value)?;
                }
                _ => self.character(next, &mut value)?,
            }
        }
        (self.at > start).then_some(Word {
            range: start..self.at,
            value,
        })
    }

    fn double_quoted(&mut self, value: &mut Option<String>) -> Option<()> {
        loop {
            let next = self.rest().chars().next()?;
            if next == '"' {
                self.at += 1;
                return Some(());
            }
            self.character(next, value)?;
        }
    }

    fn character(&mut self, next: char, value: &mut Option<String>) -> Option<()> {
        match next {
            '\\' => {
                self.at += 1;
                let escaped = self.rest().chars().next()?;
                self.at += escaped.len_utf8();
                if escaped != '\n' {
                    push(value, Some(escaped.encode_utf8(&mut [0; 4])));
                }
            }
            '`' => {
                self.at += 1;
                self.at += self.rest().find('`')? + 1;
                *value = None;
            }
            '$' => self.expansion(value)?,
            _ => {
                self.at += next.len_utf8();
                push(value, Some(next.encode_utf8(&mut [0; 4])));
            }
        }
        Some(())
    }

    fn expansion(&mut self, value: &mut Option<String>) -> Option<()> {
        self.at += 1;
        if self.take("(") {
            *value = None;
            return self.skip_substitution();
        }
        let is_braced = self.take("{");
        let rest = self.rest();
        let is_in_name = |c: char| c == '_' || c.is_ascii_alphanumeric();
        let name = &rest[..rest.len() - rest.trim_start_matches(is_in_name).len()];
        self.at += name.len();
        if is_braced && !self.take("}") {
            *value = None;
            self.at += self.rest().find('}')? + 1;
            return Some(());
        }
        push(value, self.variables.get(name).map(String::as_str));
        Some(())
    }

    fn skip_substitution(&mut self) -> Option<()> {
        let outer = std::mem::take(&mut self.heredocs);
        self.skip_to_closing_parenthesis()?;
        self.heredocs = outer;
        Some(())
    }

    fn skip_to_closing_parenthesis(&mut self) -> Option<()> {
        let mut depth = 1;
        while depth > 0 {
            let next = self.rest().chars().next()?;
            self.at += next.len_utf8();
            match next {
                '(' => depth += 1,
                ')' => depth -= 1,
                '\\' => self.at += self.rest().chars().next()?.len_utf8(),
                '\'' => self.at += self.rest().find('\'')? + 1,
                '"' => self.double_quoted(&mut None)?,
                '<' if self.take("<<") => {}
                '<' if self.take("<") => {
                    let _ = self.take("-");
                    self.skip_spaces();
                    let delimiter = self.word().and_then(|word| word.value);
                    self.heredocs.extend(delimiter);
                }
                '\n' => self.skip_heredocs(),
                _ => {}
            }
        }
        Some(())
    }
}

fn push(value: &mut Option<String>, text: Option<&str>) {
    match (value.as_mut(), text) {
        (Some(value), Some(text)) => value.push_str(text),
        _ => *value = None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logs(script: &str) -> Vec<String> {
        let files = log_files(script, Path::new("/work"), Path::new("/home/dana"));
        let files = files.into_iter().map(|file| file.display().to_string());
        files.collect()
    }

    #[test]
    fn the_main_command_is_the_first_that_does_the_work() {
        let same = |script| assert_eq!(main_command(script), Some(script));
        same("npm run dev");
        same(r#"cargo nextest run -E 'test(a) | test(b; c)' "$X""#);
        for (script, main) in [
            (
                r#"git add -A; mise test --staged > /tmp/test.log 2>&1; echo "exit $?"; tail -5 /tmp/test.log"#,
                "mise test --staged",
            ),
            (
                "WSL_DISTRO_NAME=Ubuntu mise look start --many 5 &> look.log",
                "mise look start --many 5",
            ),
            (
                "cd /work && export A=1; ( time mise lint > lint.out 2>&1 ) & wait",
                "mise lint",
            ),
            ("set -o pipefail; ./dev look 2>&1 | tail -8", "./dev look"),
            ("timeout -k 5 600 nice -n 10 npm test", "npm test"),
            (
                "python3 - <<E\nx\nE\ngit status -s; make > a.log 2>&1; echo $?",
                "make",
            ),
            (
                "# checks\nD=$(mktemp -d /tmp/x.XX); make \\\n  all",
                "make \\\n  all",
            ),
            ("if true; then make; fi", "make"),
            ("python3 - <<'E'\nmake; it\nE\nmake", "python3 -"),
            (
                "command -v cargo >/dev/null || exit 1; cargo test",
                "cargo test",
            ),
            (
                "make release && curl -sf localhost:3000 >/dev/null",
                "make release",
            ),
            (
                "files=(a.rs b.rs); for f in x; do rustfmt $f; done",
                "rustfmt $f",
            ),
            (
                "for ((i=0; i<30; i++)); do curl localhost; done",
                "curl localhost",
            ),
            ("make && echo 'cut", "make"),
            ("cat > run.sh <<E\nnpm start\nE\nsh run.sh", "sh run.sh"),
            ("run() { make \"$1\"; }; run all", "make \"$1\""),
        ] {
            assert_eq!(main_command(script), Some(main), "{script}");
        }
    }

    #[test]
    fn a_title_is_one_line_and_never_missing_for_a_script() {
        let title = |script| command_title(script).unwrap();
        assert_eq!(title("cd /work; make \\\n  all > a.log"), "make");
        assert_eq!(title("sleep 5; cat done\nls"), "sleep 5; cat done");
        assert_eq!(command_title(" \n"), None);
    }

    #[test]
    fn a_script_that_only_waits_or_is_cut_has_no_main_command() {
        for script in [
            "",
            "until [ -f done ]; do sleep 5; done; cat done",
            "echo 'it",
            "make \"$(ls",
            "make >",
        ] {
            assert_eq!(main_command(script), None, "{script}");
        }
    }

    #[test]
    fn log_files_are_where_the_commands_send_what_they_print() {
        for (script, files) in [
            (
                "make > /tmp/a.log 2>&1; tail -5 /tmp/a.log",
                &["/tmp/a.log"][..],
            ),
            ("cd web && make &>> 'a b.log'", &["/work/web/a b.log"]),
            (
                "(cd web; make >one) & make >| two; wait",
                &["/work/web/one", "/work/two"],
            ),
            ("{ make; } > ~/a.log", &["/home/dana/a.log"]),
            ("L=/tmp/a; make 1>\"$L/${L}.log\"", &["/tmp/a//tmp/a.log"]),
            ("make 2>&1 | tee -a a.log | tail -3", &["/work/a.log"]),
            ("make > a; make > b; make >> a", &["/work/b", "/work/a"]),
            (
                "make > a && git commit -m \"$(cat <<'E'\nIt's (done\nE\n)\"; lint > b",
                &["/work/a", "/work/b"],
            ),
            (
                "make > a; echo $(( 1 << 2 )); lint > b",
                &["/work/a", "/work/b"],
            ),
        ] {
            assert_eq!(logs(script), files, "{script}");
        }
    }

    #[test]
    fn a_file_that_isnt_a_log_or_whose_name_isnt_known_is_left_out() {
        for script in [
            "make 2> errors.log",
            "cat > run.sh <<'E'\nmake > a.log\nE\nsh run.sh",
            "echo done >> a.log",
            "make > \"$D/a.log\"",
            "D=$(mktemp -d); make > $D/a.log",
            "make < a.txt >&2",
            "make <<< a > `name`",
        ] {
            assert_eq!(logs(script), [""; 0], "{script}");
        }
        let many: String = (0..20).map(|at| format!("make > {at}\n")).collect();
        assert_eq!(logs(&many).len(), MAX_LOG_FILES);
        assert_eq!(logs(&many).last().unwrap(), "/work/19");
    }

    #[test]
    fn a_cut_or_odd_script_never_panics() {
        let whole =
            "cd ~/é && L='x' make \"${A:-$(b \"c)\")}\" 2>&1 >\"$L\" <<-E | tee `d` &> f\\\n\n E\n";
        for at in whole.char_indices().map(|(at, _)| at) {
            for part in [&whole[..at], &whole[at..]] {
                main_command(part);
                logs(part);
            }
        }
    }
}
