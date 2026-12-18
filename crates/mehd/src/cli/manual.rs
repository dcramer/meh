pub const HELP: &str = "\
meh runs coding agents, each in its own git worktree.
Alone, it says what needs you, what's running and what's waiting.

Using meh
  meh thread          List threads
                      start, follow, read, send, answer, stop, archive
  meh project         List your projects
  meh profile         List your profiles
  meh connector       List your connectors

Running a device
  meh status          How mehd is doing here
  meh doctor          Find out what's wrong, here or on another device
  meh logs            What mehd wrote down. -f goes on
  meh update          Start a newer version now
  meh start           Start mehd. Also: stop, restart
  meh audit           What your devices did
  meh device          List your devices
                      rename, tag, suspend, resume, remove

Setting up, once
  meh setup gateway   Make this device your gateway
  meh setup join      Join one, so threads can run here too
  meh setup code      Connect a client or another device
                      reset, uninstall

  meh completions     For bash, zsh or fish
  meh help            More about a command

Every command takes --json, and --help.";

pub const SERVICE: &str = "\
mehd runs meh on this device, in the background. A service starts it, so you don't
have to. Everything you type is meh. See: meh --help";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Cli;
    use clap::CommandFactory;

    #[test]
    fn the_help_names_every_command() {
        let all = Cli::command();
        all.clone().debug_assert();
        for command in all.get_subcommands() {
            let name = command.get_name();
            assert!(HELP.contains(name), "{name}");
            for verb in command.get_subcommands() {
                let is_there = verb.get_name() == "list" || HELP.contains(verb.get_name());
                assert!(is_there, "{name} {}", verb.get_name());
            }
        }
        let help = all.clone().try_get_matches_from(["meh", "--help"]);
        let help = help.unwrap_err().to_string();
        assert!(help.contains("Alone, it says what needs you"), "{help}");
    }
}
