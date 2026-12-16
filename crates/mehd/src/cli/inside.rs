use super::{commands::Cli, completions, manual, out::Out, text_or_input};
use crate::{
    door,
    problem::{Done, Problem, Result},
    tools::definitions::{Argument, Kind, TOOLS, Tool},
};
use clap::{
    Arg, ArgAction, ArgMatches, CommandFactory, builder::PossibleValuesParser, value_parser,
};
use serde_json::{Map, Value, json};
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

pub struct Inside {
    socket: PathBuf,
    key: String,
}

const NOUNS: [(&str, &str, &str); 3] = [
    (
        "thread",
        "Start, message, read and stop other threads",
        "list",
    ),
    (
        "computer",
        "Computers that could run a thread in this project",
        "list",
    ),
    ("pr", "This thread's pull request", "status"),
];

impl Inside {
    pub fn from_environment() -> Option<Self> {
        Some(Self {
            socket: std::env::var_os(door::SOCKET)?.into(),
            key: std::env::var(door::KEY).ok()?,
        })
    }

    pub fn here() -> Option<Self> {
        let inside = Self::from_environment()?;
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let own = inside.socket.parent()?.parent()?;
        let home = std::env::var_os("MEH_HOME").map(PathBuf::from);
        let is_for_trying_another_meh = home.is_some_and(|home| real(&home) != real(own));
        (!is_for_trying_another_meh).then_some(inside)
    }

    pub fn ask(&self, method: &str, params: Value) -> Result<Value> {
        door::ask(&self.socket, Some(&self.key), method, params)
    }

    pub fn run(&self, args: &[OsString], out: Out) -> Result<()> {
        let words: Vec<_> = args
            .iter()
            .map(|arg| arg.to_string_lossy())
            .filter(|arg| arg != "--json")
            .collect();
        let words: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
        match words.as_slice() {
            [] | ["help" | "--help" | "-h"] => {
                let about = self.ask("about", Value::Null).unwrap_or_default();
                out.say(manual::inside(&about).trim_end());
                out.data(&json!({"commands": crate::tools::definitions::definitions()}));
                return Ok(());
            }
            ["help", topic] if manual::topic(topic).is_some() => {
                out.say(manual::topic(topic).unwrap_or_default().trim_end());
                return Ok(());
            }
            ["completions", shell] => return completions::print(shell),
            _ => {}
        }
        if let Some(refusal) = refuse(&words) {
            return Err(refusal);
        }
        let asked_for_help = words[0] == "help";
        let mut line: Vec<&str> = vec!["meh"];
        line.extend(words.iter().skip(usize::from(asked_for_help)));
        if asked_for_help {
            line.push("--help");
        }
        let matches = match command().try_get_matches_from(line) {
            Ok(matches) => matches,
            Err(error) if asked_for_help && error.use_stderr() => {
                return Err(manual::unknown(&words[1..].join(" ")));
            }
            Err(error) => return out.not_run(&error),
        };
        let (tool, matches) = typed_tool(&matches)?;
        let arguments = arguments(tool, matches)?;
        let done = self.use_tool(tool, arguments)?;
        out.say(&done.text);
        out.data(&done.data);
        Ok(())
    }

    fn use_tool(&self, tool: &Tool, arguments: Value) -> Result<Done> {
        let asked = json!({"name": tool.name, "arguments": arguments});
        match self.ask("command", asked) {
            Ok(answer) => serde_json::from_value::<Result<Done>>(answer)
                .map_err(|error| Problem::from(error.to_string()))?,
            Err(problem) if mehd_is_older_than_this_command(&problem) => {
                self.use_older(tool, arguments)
            }
            Err(problem) => Err(problem),
        }
    }

    fn use_older(&self, tool: &Tool, arguments: Value) -> Result<Done> {
        let arguments = arguments_for_older(arguments)?;
        let reply = self.ask("call", json!({"name": tool.name, "arguments": arguments}))?;
        let content = reply["content"].as_array().into_iter().flatten();
        let text = content.filter_map(|block| block["text"].as_str());
        let text = text.collect::<Vec<_>>().join("\n");
        if reply["isError"] == true {
            return Err(text.into());
        }
        let data = json!({"text": text});
        Ok(Done { text, data })
    }
}

fn mehd_is_older_than_this_command(problem: &Problem) -> bool {
    problem.text.starts_with("mehd has no method")
}

fn arguments_for_older(mut arguments: Value) -> Result<Value> {
    if let Some(deadline) = arguments["deadline"].as_str() {
        let minutes = crate::words::minutes(deadline).map_err(Problem::usage)?;
        arguments["minutes"] = json!(minutes);
    }
    if let Some(ready) = arguments["ready"].as_bool() {
        arguments["draft"] = json!(!ready);
    }
    if let Some(pick) = arguments["pick"].as_u64() {
        arguments["pick"] = json!(pick.saturating_sub(1));
    }
    Ok(arguments)
}

fn refuse(words: &[&str]) -> Option<Problem> {
    let (own, yours) = (command(), Cli::command());
    let (own, yours) = (
        own.find_subcommand(words[0]),
        yours.find_subcommand(words[0])?,
    );
    let line = match (own, words.get(1)) {
        (None, _) if words[0] == "help" => return None,
        (None, Some(verb)) if yours.find_subcommand(verb).is_some() => words[..2].join(" "),
        (None, _) => words[0].to_owned(),
        (Some(own), Some(verb)) => {
            yours.find_subcommand(verb)?;
            if own.find_subcommand(verb).is_some() {
                return None;
            }
            words[..2].join(" ")
        }
        (Some(_), None) => return None,
    };
    let why = format!("meh {line} is for the person, outside a thread");
    Some(Problem::refused(why).hint(format!("meh ask \"Could you run meh {line}?\"")))
}

pub fn command() -> clap::Command {
    let root = clap::Command::new("meh")
        .version(env!("CARGO_PKG_VERSION"))
        .disable_help_subcommand(true)
        .subcommand_required(true)
        .arg(
            Arg::new("json")
                .long("json")
                .help("Answer in JSON")
                .global(true)
                .action(ArgAction::SetTrue),
        );
    let nouns = NOUNS.iter().map(|(noun, about, _)| {
        let its = TOOLS.iter().filter(|tool| tool.command[0] == *noun);
        clap::Command::new(*noun)
            .about(*about)
            .disable_help_subcommand(true)
            .subcommands(its.map(subcommand_for))
    });
    let verbs = TOOLS.iter().filter(|tool| tool.command.len() == 1);
    root.subcommands(nouns)
        .subcommands(verbs.map(subcommand_for))
}

fn subcommand_for(tool: &Tool) -> clap::Command {
    let verb = tool.command.last().copied().unwrap_or_default();
    let all = tool.arguments.iter().flat_map(option);
    clap::Command::new(verb)
        .about(tool.about)
        .args(all)
        .args(old_option(tool.name))
}

fn old_option(tool: &str) -> Option<Arg> {
    match tool {
        "wait" => {
            let minutes = Arg::new("minutes").long("minutes").hide(true);
            Some(minutes.conflicts_with("deadline"))
        }
        "thread_list" => {
            let project = Arg::new("project").long("project").hide(true);
            Some(project.action(ArgAction::SetTrue).conflicts_with("scope"))
        }
        _ => None,
    }
}

fn file_option(argument: &Argument) -> &'static str {
    kept_until_the_program_ends(format!("{}-file", argument.name))
}

fn kept_until_the_program_ends(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn option(argument: &Argument) -> Vec<Arg> {
    let mut arg = Arg::new(argument.name).help(argument.about);
    if !argument.positional {
        arg = arg.long(argument.option());
        if let Some(short) = argument.short {
            arg = arg.short(short);
        }
    }
    let is_needed = argument.required;
    match argument.kind {
        Kind::LongText if argument.positional => {
            let about = format!("{}. Or - for standard input", argument.about);
            vec![arg.help(about).required(is_needed)]
        }
        Kind::LongText => {
            let file = file_option(argument);
            let about = "The same, from a file. Or - for standard input";
            let other = Arg::new(file).long(file).value_name("FILE").help(about);
            let arg = arg.conflicts_with(file);
            let arg = if is_needed {
                arg.required_unless_present(file)
            } else {
                arg
            };
            vec![arg, other]
        }
        Kind::FileContents => {
            let about = format!("{}: a file. Defaults to standard input", argument.about);
            vec![arg.value_name("FILE").help(about)]
        }
        Kind::Text => vec![arg.required(is_needed)],
        Kind::OneOf(all) => vec![arg.value_parser(PossibleValuesParser::new(all))],
        Kind::List => vec![arg.action(ArgAction::Append)],
        Kind::Number => vec![arg.value_parser(value_parser!(u64))],
        Kind::Flag => vec![arg.action(ArgAction::SetTrue)],
    }
}

fn typed_tool(matches: &ArgMatches) -> Result<(&'static Tool, &ArgMatches)> {
    let (first, below) = matches.subcommand().ok_or("say what to do")?;
    let (command, matches) = match below.subcommand() {
        Some((verb, its)) => (vec![first, verb], its),
        None => match NOUNS.iter().find(|(noun, ..)| *noun == first) {
            Some((_, _, usual)) => (vec![first, usual], below),
            None => (vec![first], below),
        },
    };
    let tool = TOOLS.iter().find(|tool| tool.command == command.as_slice());
    let nothing = || Problem::usage(format!("meh has no command {}", command.join(" ")));
    Ok((tool.ok_or_else(nothing)?, matches))
}

fn arguments(tool: &Tool, matches: &ArgMatches) -> Result<Value> {
    let text = |name: &str| matches.try_get_one::<String>(name).ok().flatten().cloned();
    let is_set = |name: &str| matches!(matches.try_get_one::<bool>(name), Ok(Some(true)));
    let mut given = Map::new();
    for argument in tool.arguments {
        let name = argument.name;
        let value = match argument.kind {
            Kind::Text | Kind::OneOf(_) => json!(text(name)),
            Kind::LongText if argument.positional => {
                json!(text(name).map(text_or_input).transpose()?)
            }
            Kind::LongText => match text(file_option(argument)) {
                Some(file) if file != "-" => json!(contents(Path::new(&file))?),
                Some(input) => json!(text_or_input(input)?),
                None => json!(text(name)),
            },
            Kind::FileContents => match text(name).filter(|file| file != "-") {
                Some(file) => {
                    let file = Path::new(&file);
                    given.insert("kind".into(), json!(kind_of(file)));
                    let title = file.file_name().map(|name| name.to_string_lossy());
                    given.insert("title".into(), json!(title));
                    json!(contents(file)?)
                }
                None => json!(text_or_input("-".to_owned())?),
            },
            Kind::List => {
                let all = matches.try_get_many::<String>(name).ok().flatten();
                json!(all.map(Iterator::collect::<Vec<_>>))
            }
            Kind::Number => json!(matches.try_get_one::<u64>(name).ok().flatten()),
            Kind::Flag if is_set(name) => json!(true),
            Kind::Flag => Value::Null,
        };
        if !value.is_null() {
            given.insert(name.to_owned(), value);
        }
    }
    match tool.name {
        "wait" => {
            if let Some(minutes) = text("minutes") {
                given.insert("deadline".into(), json!(minutes));
            }
        }
        "thread_list" if is_set("project") => {
            given.insert("scope".into(), json!("project"));
        }
        _ => {}
    }
    Ok(Value::Object(given))
}

fn contents(file: &Path) -> Result<String> {
    std::fs::read_to_string(file).map_err(|error| {
        let file = file.display();
        match error.kind() {
            io::ErrorKind::InvalidData => {
                Problem::from(format!("{file} isn't text, and that's all this can show"))
            }
            _ => Problem::from(format!("couldn't read {file}: {error}")),
        }
    })
}

fn kind_of(file: &Path) -> &'static str {
    match file.extension().and_then(|end| end.to_str()) {
        Some("csv") => "table",
        Some("html" | "htm") => "html",
        Some("json") => "chart",
        _ => "markdown",
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::problem::Exit;

    pub fn read(line: &str) -> Result<(&'static str, Value)> {
        let words = shlex::split(line).unwrap();
        let words = words.into_iter().map(OsString::from).collect();
        let matches = command()
            .try_get_matches_from(crate::cli::old::modern(words))
            .map_err(|error| Problem::usage(error.to_string()))?;
        let (tool, matches) = typed_tool(&matches)?;
        Ok((tool.name, arguments(tool, matches)?))
    }

    #[test]
    fn every_tool_is_a_command_with_the_same_arguments_and_words() {
        let all = command();
        all.clone().debug_assert();
        let mut commands = 0;
        for tool in TOOLS {
            let found = tool
                .command
                .iter()
                .try_fold(&all, |at, word| at.find_subcommand(word));
            let found = found.unwrap_or_else(|| panic!("{} has no command", tool.name));
            assert_eq!(found.get_about().unwrap().to_string(), tool.about);
            for argument in tool.arguments {
                let its = found
                    .get_arguments()
                    .find(|arg| arg.get_id() == argument.name);
                let its = its.unwrap_or_else(|| panic!("{}: {}", tool.name, argument.name));
                let help = its.get_help().unwrap().to_string();
                assert!(help.starts_with(argument.about), "{help}");
            }
            commands += 1;
        }
        let leaves = all
            .get_subcommands()
            .map(|one| one.get_subcommands().count().max(1));
        assert_eq!(leaves.sum::<usize>(), commands);
        for (noun, _, usual) in NOUNS {
            assert_eq!(
                typed_tool(&all.clone().get_matches_from(["meh", noun]))
                    .unwrap()
                    .0
                    .command,
                [noun, usual]
            );
        }
    }

    #[test]
    fn what_is_typed_is_what_the_tool_gets() {
        for (line, name, expected) in [
            (
                "meh ask Which? -c A -c B --pick 2",
                "ask_user",
                json!({"question": "Which?", "choices": ["A", "B"], "pick": 2}),
            ),
            (
                "meh thread start 'Train it' --on gpu --model haiku",
                "thread_start",
                json!({"prompt": "Train it", "on": "gpu", "model": "haiku"}),
            ),
            ("meh thread", "thread_list", json!({})),
            (
                "meh thread list --scope project",
                "thread_list",
                json!({"scope": "project"}),
            ),
            (
                "meh computer list --tag gpu",
                "computers",
                json!({"tag": "gpu"}),
            ),
            (
                "meh wait --thread a --thread b --deadline 1h",
                "wait",
                json!({"threads": ["a", "b"], "deadline": "1h"}),
            ),
            (
                "meh pr open --title a --body b --ready",
                "pr_open",
                json!({"title": "a", "body": "b", "ready": true}),
            ),
            ("meh pr", "pr_status", json!({})),
        ] {
            assert_eq!(read(line), Ok((name, expected)), "{line}");
        }
    }

    #[test]
    fn what_agents_typed_before_still_works() {
        for (line, name, expected) in [
            (
                "meh wait threads a b --minutes 5",
                "wait",
                json!({"threads": ["a", "b"], "deadline": "5"}),
            ),
            (
                "meh wait --minutes 5 checks",
                "wait",
                json!({"for": "checks", "deadline": "5"}),
            ),
            (
                "meh thread list --project",
                "thread_list",
                json!({"scope": "project"}),
            ),
            (
                "meh computers --tag gpu",
                "computers",
                json!({"tag": "gpu"}),
            ),
            (
                "meh pr open --title a --body b",
                "pr_open",
                json!({"title": "a", "body": "b"}),
            ),
        ] {
            assert_eq!(read(line), Ok((name, expected)), "{line}");
        }
        let given = json!({"deadline": "2h", "ready": true, "pick": 1});
        let older = arguments_for_older(given).unwrap();
        assert_eq!(
            (&older["minutes"], &older["draft"], &older["pick"]),
            (&json!(120.0), &json!(false), &json!(0))
        );
    }

    #[test]
    fn long_text_and_what_to_show_can_come_from_a_file() {
        let folder = std::env::temp_dir().join(format!("meh-inside-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let (body, table) = (folder.join("pr.md"), folder.join("bench.csv"));
        std::fs::write(&body, "What it does").unwrap();
        std::fs::write(&table, "a,b").unwrap();
        let line = format!("meh pr open --title a --body-file '{}'", body.display());
        assert_eq!(read(&line).unwrap().1["body"], "What it does");
        let line = format!("meh show '{}'", table.display());
        let expected = json!({"content": "a,b", "kind": "table", "title": "bench.csv"});
        assert_eq!(read(&line), Ok(("show", expected)));
        let line = format!("meh show '{}' --kind markdown --title T", table.display());
        assert_eq!(read(&line).unwrap().1["kind"], "markdown");
        std::fs::write(&table, [0xff, 0xfe]).unwrap();
        let problem = read(&format!("meh show '{}'", table.display())).unwrap_err();
        assert!(problem.text.contains("isn't text"), "{problem}");
        std::fs::remove_dir_all(folder).unwrap();
        assert_eq!(read("meh pr open --title a").unwrap_err().exit, Exit::Usage);
    }

    #[test]
    fn running_meh_is_refused_in_a_thread() {
        for line in [
            "restart",
            "status",
            "doctor",
            "setup code",
            "thread archive",
            "thread answer",
            "computer remove",
            "project",
            "connector add",
        ] {
            let words: Vec<_> = line.split(' ').collect();
            let problem = refuse(&words).unwrap_or_else(|| panic!("{line} is allowed"));
            assert_eq!(problem.exit, Exit::Refused);
            assert!(
                problem.text.starts_with(&format!("meh {line} is for")),
                "{problem}"
            );
        }
        for line in [
            "thread",
            "thread start",
            "computer list",
            "wait",
            "ask",
            "pr open",
            "nonsense",
        ] {
            let words: Vec<_> = line.split(' ').collect();
            assert_eq!(refuse(&words), None, "{line}");
        }
    }
}
