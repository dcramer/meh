pub const HELP: &str = "\
meh runs coding agents, each in its own git worktree. You use it in the apps. This
command is for setting a device up, and for when something is wrong.
Alone, it says how this device is doing, and what's wrong with any of them.

When something is wrong
  meh status          The same as meh alone
  meh doctor          Find out what's wrong, here or on another device
  meh logs            What mehd wrote down. -f goes on
  meh start           Start mehd. Also: stop, restart
  meh update          Install a newer version, or check for one
  meh device          List your devices
                      block, unblock, remove, scope
  meh audit           What your devices did

Setting up, once
  meh setup gateway   Make this device your gateway
  meh setup join      Join one, so threads can run here too
  meh setup code      Connect a client or another device
                      reset, uninstall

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
        assert!(
            help.contains("Alone, it says how this device is doing"),
            "{help}"
        );
    }
}
