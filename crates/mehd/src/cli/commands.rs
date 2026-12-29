use super::manual;
use clap::{Args, Parser, Subcommand};
use meh_link::{pairing::Code, release::VERSION};
use std::{net::IpAddr, str::FromStr};

const LISTEN: &str = "Listen on this address only, not on the local network and VPNs it finds. auto finds them again";
const FINDS_THEM: &str = "auto";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listen {
    WhereItCan,
    At(IpAddr),
}

impl FromStr for Listen {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if text == FINDS_THEM {
            return Ok(Self::WhereItCan);
        }
        let ip = text.parse().map(Self::At);
        ip.map_err(|_| format!("it's an IP address, or {FINDS_THEM}"))
    }
}

impl Listen {
    pub fn named(all: &[Self]) -> Result<Option<Vec<IpAddr>>, String> {
        let ips = all.iter().filter_map(|it| match it {
            Self::At(ip) => Some(*ip),
            Self::WhereItCan => None,
        });
        let ips: Vec<_> = ips.collect();
        if !ips.is_empty() && ips.len() < all.len() {
            return Err(format!(
                "--listen takes {FINDS_THEM} or addresses, not both"
            ));
        }
        Ok((!all.is_empty()).then_some(ips))
    }
}

#[derive(Parser)]
#[command(
    name = "meh",
    version = VERSION,
    disable_help_subcommand = true,
    override_help = manual::HELP
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[arg(help = "Answer in JSON", long, global = true)]
    pub json: bool,
}

#[derive(Parser)]
#[command(name = "mehd", version = VERSION, override_help = manual::SERVICE)]
pub struct Service {
    #[command(flatten)]
    pub run: Run,
}

#[derive(Args, Default)]
pub struct Run {
    #[arg(help = "Run as a gateway", long)]
    pub gateway: bool,
    #[arg(
        help = "Join a gateway, then run",
        long,
        value_name = "ADDRESS",
        conflicts_with = "gateway"
    )]
    pub join: Option<String>,
    #[arg(help = "The one-time code from the app", long)]
    pub code: Option<Code>,
    #[arg(
        help = LISTEN,
        long,
        value_name = "ADDRESS",
        requires = "gateway"
    )]
    pub listen: Vec<Listen>,
}

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "List your devices, and block, unblock or remove one")]
    Device {
        #[command(subcommand)]
        what: Option<Device>,
    },

    #[command(about = "See how this device is doing, and what's wrong. The same as meh alone")]
    Status,
    #[command(about = "Check that everything works, and what to do if it doesn't")]
    Doctor {
        #[arg(help = "Another device of yours. Defaults to this one")]
        device: Option<String>,
        #[arg(help = "Print a report to share, without secrets in it", long)]
        report: bool,
    },
    #[command(about = "Show mehd's log on this device")]
    Logs {
        #[arg(help = "Keep following the log", long, short)]
        follow: bool,
        #[arg(help = "How many lines", long, short = 'n', default_value_t = 50)]
        lines: usize,
    },
    #[command(about = "Update meh, if there's anything newer")]
    Update {
        #[arg(
            help = "Another device of yours. Defaults to this one",
            conflicts_with = "all"
        )]
        device: Option<String>,
        #[arg(help = "Every device with an update waiting", long)]
        all: bool,
        #[arg(help = "Just check, don't install", long)]
        check: bool,
        #[arg(help = "Install a build you made on all your devices, from the folder that mise install-meh put it in", long, value_name = "FOLDER", conflicts_with_all = ["device", "all", "check"])]
        from: Option<std::path::PathBuf>,
    },
    #[command(about = "Start mehd in the background, or restart it")]
    Start,
    #[command(about = "Stop mehd, and don't start it again")]
    Stop,
    #[command(about = "Stop mehd and start it again")]
    Restart,
    #[command(about = "Show what your devices did, newest last")]
    Audit {
        #[arg(help = "How many lines", long, short = 'n', default_value_t = 50)]
        limit: u32,
    },

    #[command(about = "Set this device up, or take meh off it")]
    Setup {
        #[command(subcommand)]
        what: Option<Setup>,
    },

    #[command(about = "Say more about a command")]
    Help { topic: Vec<String> },
}

#[derive(Subcommand)]
pub enum Device {
    #[command(about = "List them, with what they are and what they run")]
    List {
        #[arg(help = "Only ones with this tag", long)]
        tag: Option<String>,
    },
    #[command(
        alias = "suspend",
        about = "Block one until you unblock it. Also an app, phone or script"
    )]
    Block { device: String },
    #[command(alias = "resume", about = "Let a blocked one back in")]
    Unblock { device: String },
    #[command(about = "Cut one off from your gateway. Also an app, phone or script")]
    Remove {
        device: String,
        #[arg(help = "Don't ask first", long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum Setup {
    #[command(about = "Make this device your gateway: the one your clients connect to")]
    Gateway {
        #[arg(help = "The one-time code from the app", long)]
        code: Option<Code>,
        #[arg(
            help = LISTEN,
            long,
            value_name = "ADDRESS"
        )]
        listen: Vec<Listen>,
        #[arg(
            help = "First leave the gateway this device belongs to, if that doesn't answer",
            long
        )]
        leave: bool,
    },
    #[command(about = "Join a gateway, so threads can run on this device too")]
    Join {
        #[arg(
            help = "The gateway's address, or the link `meh setup code` gives. Defaults to the one tried last"
        )]
        address: Option<String>,
        #[arg(help = "The one-time code from the app", long)]
        code: Option<Code>,
        #[arg(
            help = "Join as a script with this name, not as this device",
            long,
            value_name = "NAME",
            requires = "address"
        )]
        script: Option<String>,
        #[arg(
            help = "First leave the gateway this device belongs to. Its threads stay on this device",
            long,
            conflicts_with = "script"
        )]
        leave: bool,
    },
    #[command(about = "Show a code for connecting a client or another device")]
    Code,
    #[command(about = "Leave the gateway this device joined")]
    Reset {
        #[arg(help = "Don't ask first", long)]
        yes: bool,
    },
    #[command(about = "Remove meh from this device")]
    Uninstall {
        #[arg(help = "Don't ask first. Your threads stay", long)]
        yes: bool,
        #[arg(help = "Also delete every thread, worktree and sign-in here", long)]
        delete_threads: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use meh_link::cli_error::ExitCode;
    use serde::Serialize;
    use std::{fs, path::Path};

    const WRITE: &str = "MEH_WRITE_TYPES";
    const DOCS_JSON: &str = "../../web/site/src/docs/commands.json";

    #[derive(Serialize)]
    struct CliDocs {
        commands: Vec<CommandDoc>,
        exits: Vec<ExitDoc>,
    }

    #[derive(Serialize)]
    struct CommandDoc {
        name: String,
        about: String,
        args: Vec<ArgDoc>,
        flags: Vec<FlagDoc>,
    }

    #[derive(Serialize)]
    struct ArgDoc {
        name: String,
        required: bool,
        multiple: bool,
        help: String,
    }

    #[derive(Serialize)]
    struct FlagDoc {
        #[serde(skip_serializing_if = "Option::is_none")]
        short: Option<String>,
        long: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        value_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        default: Option<String>,
        help: String,
    }

    #[derive(Serialize)]
    struct ExitDoc {
        code: u8,
        name: String,
    }

    fn flag_doc(arg: &clap::Arg) -> Option<FlagDoc> {
        let long = arg.get_long()?;
        if matches!(long, "help" | "version") || arg.is_hide_set() {
            return None;
        }
        let takes_value = arg.get_action().takes_values();
        let value_name = takes_value.then(|| {
            arg.get_value_names()
                .and_then(|names| names.first())
                .map(|name| name.as_str().to_lowercase())
                .unwrap_or_else(|| arg.get_id().as_str().to_lowercase())
        });
        let default = takes_value
            .then(|| {
                arg.get_default_values()
                    .first()
                    .and_then(|val| val.to_str())
                    .map(str::to_owned)
            })
            .flatten();
        Some(FlagDoc {
            short: arg.get_short().map(|c| format!("-{c}")),
            long: format!("--{long}"),
            value_name,
            default,
            help: arg.get_help().map(ToString::to_string).unwrap_or_default(),
        })
    }

    fn collect(prefix: &str, cmd: &clap::Command, out: &mut Vec<CommandDoc>) {
        let visible_subs: Vec<_> = cmd
            .get_subcommands()
            .filter(|sub| !sub.is_hide_set() && sub.get_name() != "help")
            .collect();
        if !visible_subs.is_empty() {
            for sub in visible_subs {
                let name = if prefix.is_empty() {
                    sub.get_name().to_owned()
                } else {
                    format!("{prefix} {}", sub.get_name())
                };
                collect(&name, sub, out);
            }
            return;
        }
        let args = cmd
            .get_arguments()
            .filter(|arg| arg.is_positional() && !arg.is_hide_set())
            .map(|arg| ArgDoc {
                name: arg
                    .get_value_names()
                    .and_then(|names| names.first())
                    .map(|name| name.as_str().to_lowercase())
                    .unwrap_or_else(|| arg.get_id().as_str().to_lowercase()),
                required: arg.is_required_set(),
                multiple: matches!(arg.get_action(), clap::ArgAction::Append),
                help: arg.get_help().map(ToString::to_string).unwrap_or_default(),
            })
            .collect();
        let flags = cmd
            .get_arguments()
            .filter(|arg| !arg.is_positional() && !arg.is_global_set())
            .filter_map(flag_doc)
            .collect();
        out.push(CommandDoc {
            name: prefix.to_owned(),
            about: cmd.get_about().map(ToString::to_string).unwrap_or_default(),
            args,
            flags,
        });
    }

    fn exit_name(exit: ExitCode) -> &'static str {
        match exit {
            ExitCode::Failed => "failed",
            ExitCode::Usage => "usage",
            ExitCode::Refused => "refused",
            ExitCode::Unreachable => "unreachable",
            ExitCode::TimedOut => "timed_out",
            ExitCode::NotStarted => "not_started",
            ExitCode::NotSetUp => "not_set_up",
        }
    }

    #[test]
    fn cli_docs_metadata_matches_commands() {
        let root = Cli::command();
        let mut commands = Vec::new();
        for sub in root.get_subcommands().filter(|sub| !sub.is_hide_set()) {
            collect(sub.get_name(), sub, &mut commands);
        }
        let exits = [
            ExitCode::Failed,
            ExitCode::Usage,
            ExitCode::Refused,
            ExitCode::Unreachable,
            ExitCode::TimedOut,
            ExitCode::NotStarted,
            ExitCode::NotSetUp,
        ]
        .into_iter()
        .map(|exit| ExitDoc {
            code: exit as u8,
            name: exit_name(exit).to_owned(),
        })
        .collect();
        let docs = CliDocs { commands, exits };
        let rendered = format!("{}\n", serde_json::to_string_pretty(&docs).unwrap());
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(DOCS_JSON);
        if std::env::var_os(WRITE).is_some() {
            fs::write(&file, &rendered).unwrap();
        }
        let kept = fs::read_to_string(&file).unwrap_or_default();
        assert_eq!(
            kept, rendered,
            "run mise types after changing CLI commands or flags"
        );
    }

    #[test]
    fn no_command_answers_a_permission_request_not_even_a_hidden_one() {
        fn each(prefix: &str, command: &clap::Command, all: &mut Vec<String>) {
            for sub in command.get_subcommands() {
                let names = [sub.get_name()].into_iter().chain(sub.get_all_aliases());
                all.extend(names.map(|name| format!("{prefix}{name}")));
                each(&format!("{prefix}{} ", sub.get_name()), sub, all);
            }
        }
        let mut all = vec![];
        each("", &Cli::command(), &mut all);
        assert!(all.contains(&"device block".to_owned()), "{all:?}");
        let answers = [
            "permission",
            "request",
            "review",
            "approve",
            "allow",
            "agree",
            "decline",
        ];
        for word in answers {
            let named = all.iter().find(|name| name.contains(word));
            assert_eq!(named, None, "it would let an agent answer");
            let args = ["meh", word, "1"].map(std::ffi::OsString::from);
            assert!(super::super::plumbing::read(&args).is_none(), "{word}");
            assert!(Cli::try_parse_from(args).is_err(), "{word}");
        }
    }

    #[test]
    fn where_to_listen_is_kept_named_or_found_again() {
        let named = |all: &[&str]| {
            let all: Result<Vec<Listen>, _> = all.iter().map(|it| it.parse()).collect();
            Listen::named(&all?)
        };
        assert_eq!(named(&[]), Ok(None));
        assert_eq!(named(&["auto"]), Ok(Some(vec![])));
        let both = ["10.8.0.2", "192.168.1.24"];
        let ips = both.map(|ip| ip.parse().unwrap()).to_vec();
        assert_eq!(named(&both), Ok(Some(ips)));
        assert!(named(&["auto", "10.8.0.2"]).is_err());
        assert!(named(&["wg0"]).is_err());
    }
}
