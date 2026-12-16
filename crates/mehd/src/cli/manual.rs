use crate::problem::Problem;
use serde_json::Value;

pub const OUTSIDE: &str = "\
meh runs coding agents, each in its own git worktree.
Alone, it says what needs you, what's running and what's waiting.

Using meh
  meh thread          List threads
                      start, follow, read, send, answer, stop, archive
  meh project         List your projects
  meh profile         List your profiles
  meh connector       List your connectors

Running a computer
  meh status          How mehd is doing here
  meh doctor          Find out what's wrong, here or on another computer
  meh logs            What mehd wrote down. -f goes on
  meh update          Start a newer version now
  meh start           Start mehd. Also: stop, restart
  meh audit           What your devices did
  meh computer        List your computers
                      rename, tag, remove

Setting up
  meh setup gateway   Make this computer your gateway
  meh setup join      Join one, so threads can run here too
  meh setup code      Connect an app, a computer or a script
                      reset, uninstall

  meh completions     For bash, zsh or fish
  meh help            More about a command, or about subthreads, waiting,
                      pull-requests, computers or replies

Every command takes --json, and --help.";

pub const SERVICE: &str = "\
mehd runs meh on this computer, in the background. A service starts it, so you don't
have to. Everything you type is meh. See: meh --help";

pub fn inside(about: &Value) -> String {
    let who = match (about["name"].as_str(), about["project"].as_str()) {
        (Some(name), Some(project)) => format!("{name} ({project})"),
        _ => "a thread".to_owned(),
    };
    format!("meh, from inside {who}.\n\n{TASKS}")
}

const TASKS: &str = r#"  Ask the person       meh ask "Keep the old API?" -c Yes -c No
                       Returns now. The answer comes as a message.
  Tell them something  meh reply "Tests pass. Opening the PR."
  Leave a short note   meh notify "Trying the older driver"
  Split the work       meh thread start "Write a race test" --title "Race test"
  Use another computer meh thread start "Profile the loop" --on gpu
  See your threads     meh thread list
  Read or steer one    meh thread read race-test
                       meh thread send race-test "Cover timeouts too"
  Stop one             meh thread stop race-test
  Wait, don't poll     meh wait --thread race-test --deadline 1h
                       Returns now. A message arrives when it ends.
  Show a result        meh show bench.csv
  Open a page          meh preview 3000
  Open a pull request  meh pr open --title "Fix the race" --body-file pr.md
  See its checks       meh pr status

More: meh help <topic>, for subthreads, waiting, pull-requests, computers, replies.
Every command takes --json, and --help. Nothing here ever prompts.
Exit codes: 0 done, 1 failed, 2 wrong usage, 3 refused, 4 can't be reached, 5 timed out."#;

pub const TOPICS: [&str; 5] = [
    "subthreads",
    "waiting",
    "pull-requests",
    "computers",
    "replies",
];

pub fn topic(name: &str) -> Option<&'static str> {
    Some(match name {
        "subthreads" => SUBTHREADS,
        "waiting" => WAITING,
        "pull-requests" => PULL_REQUESTS,
        "computers" => COMPUTERS,
        "replies" => REPLIES,
        _ => return None,
    })
}

pub fn unknown(what: &str) -> Problem {
    Problem::usage(format!("meh has no command or topic called {what}"))
        .detail(format!("Topics: {}", TOPICS.join(", ")))
        .hint("meh --help")
}

const SUBTHREADS: &str = r#"Subthreads: another agent, for a separate piece of work.

  meh thread start "Write a race test for refresh()" --title "Race test"

It gets a worktree of its own, branched from your last commit, so commit first if it
needs your changes. It can't see this conversation: put everything it needs to know in
the prompt. For a long one, use - and standard input:

  meh thread start - --title "Race test" < brief.md

It's called by the name of its branch, which starting it prints. The start of its ID and
its pull request, such as #482, work too.

  meh thread list                        the ones you started
  meh thread list --scope project        every open one in this project
  meh thread read race-test              its state, latest messages and changed files
  meh thread send race-test "Also ..."   it hears you before its next step
  meh thread stop race-test              interrupt it

Its commits are on its branch, in the same repository. Merge or cherry-pick them from
there. If it ran on another computer, reading it brings its commits here first.

You can have 6 running at once, nested 2 deep. Each one costs the person's money, so
split work that's really separate.
"#;

const WAITING: &str = r#"Waiting: say what you wait for, then end your turn.

  meh wait --thread race-test --thread docs --deadline 2h
  meh wait --for checks
  meh wait --for review --deadline 1d
  meh wait --for time --deadline 10m

It returns at once. When it happens, or the time is over, that comes as your next message
with what happened. Nothing runs meanwhile, so waiting costs nothing. Never poll or sleep.

Waiting for threads is over when all of them have finished, or when one needs the person.
Without --deadline it's an hour. A day is the most.

Whatever the person says ends a wait early.
"#;

const PULL_REQUESTS: &str = r#"Pull requests: commit, then let meh push and open one.

  meh pr open --title "Fix the refresh race" --body-file pr.md
  meh pr open --title "Fix the refresh race" --body "One line is enough" --ready
  meh pr status
  meh wait --for checks

It's a draft without --ready. Use this instead of git push or gh, so that meh knows which
thread it belongs to: the person sees its checks and reviews next to the thread. Pushing
to the default branch is stopped.

meh pr status has its checks, reviews and comments. After more commits, meh pr open
pushes them to the same pull request.
"#;

const COMPUTERS: &str = r#"Computers: a thread can run on another one.

  meh computer list                      which there are, with their tags
  meh computer list --tag gpu
  meh thread start "Train it" --on gpu   any computer with that tag
  meh thread start "Train it" --on linux-02
  meh thread start "Train it" --on anywhere

Without --on it runs on the same computer as the thread that starts it. From another
computer, commits come back when you read the thread.

If nothing fits, meh says who's offline and since when, and exits with 4. Try --on
anywhere, or carry on without it.
"#;

const REPLIES: &str = r#"Replies: what the person reads first.

  meh reply "Fixed. The refresh ran twice when two requests came in together."
  meh notify "Trying the older driver"
  meh ask "Keep the old API?" -c Yes -c No --pick 1
  meh show bench.csv
  meh preview 3000

A reply is your answer, in Markdown. The rest of what you write is folded away, so say
everything they need in it. For a long one, use - and standard input. Without a reply,
your last message is your answer.

A note is one line in the conversation and alerts nobody. A question marks the thread as
needing them. It returns at once, and the answer comes as a message, maybe hours later:
carry on with what doesn't depend on it, or end your turn.

What you show is a table for .csv, a chart for .json, a page for .html, and Markdown for
the rest.
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{inside, read};
    use serde_json::json;

    fn examples(text: &str) -> Vec<String> {
        let lines = text.lines().filter(|line| line.starts_with("  "));
        let commands = lines.filter_map(|line| Some(line[line.find("meh ")?..].trim()));
        let bare = commands.map(|line| line.split("  ").next().unwrap_or(line));
        bare.map(|line| line.split(" < ").next().unwrap_or(line).to_owned())
            .collect()
    }

    #[test]
    fn an_agent_can_read_the_manual_every_time() {
        let about = json!({"name": "fix-token-refresh", "project": "api-server"});
        let text = inside(&about);
        assert!(text.starts_with("meh, from inside fix-token-refresh (api-server).\n"));
        let words = text.split_whitespace().count();
        assert!(words < 400, "{words} words");
        assert!(inside(&Value::Null).starts_with("meh, from inside a thread."));
    }

    #[test]
    fn every_example_is_a_command_that_exists() {
        let mut checked = 0;
        for text in [TASKS]
            .into_iter()
            .chain(TOPICS.into_iter().filter_map(topic))
        {
            for line in examples(text) {
                let words = shlex::split(&line).unwrap();
                let result = inside::command().try_get_matches_from(words);
                assert!(result.is_ok(), "{line}: {}", result.unwrap_err());
                checked += 1;
            }
        }
        assert!(checked > 30, "{checked}");
    }

    #[test]
    fn every_command_an_agent_has_is_in_its_manual() {
        for tool in crate::tools::definitions::TOOLS {
            let text = if tool.name == "computers" {
                COMPUTERS
            } else {
                TASKS
            };
            let command = format!("meh {}", tool.command.join(" "));
            assert!(text.contains(&command), "{command}");
        }
    }

    #[test]
    fn help_outside_a_thread_names_every_command() {
        use clap::CommandFactory;
        let all = crate::cli::Cli::command();
        for command in all
            .get_subcommands()
            .filter(|command| !command.is_hide_set())
        {
            let name = command.get_name();
            assert!(OUTSIDE.contains(name), "{name}");
            for verb in command.get_subcommands().filter(|verb| !verb.is_hide_set()) {
                let is_there = verb.get_name() == "list" || OUTSIDE.contains(verb.get_name());
                assert!(is_there, "{name} {}", verb.get_name());
            }
        }
        let help = read(&["meh".into(), "--help".into()], true).err().unwrap();
        assert!(help.to_string().contains("Alone, it says what needs you"));
    }
}
