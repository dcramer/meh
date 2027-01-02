use meh_harness::{OnDevice, ToolLoading};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    OneOf(&'static [&'static str]),
    List,
    Numbers,
    Steps,
    Number,
    Flag,
    Object,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultValue {
    Flag(bool),
    Number(i64),
    Text(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub min_items: Option<usize>,
    pub max_items: Option<usize>,
    pub max_length: Option<usize>,
    pub item_min: Option<i64>,
}

impl Bounds {
    const NONE: Self = Self {
        min: None,
        max: None,
        min_items: None,
        max_items: None,
        max_length: None,
        item_min: None,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Annotations {
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
    pub open_world: bool,
}

impl Annotations {
    const READ_ONLY: Self = Self {
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    };

    const NON_DESTRUCTIVE_IDEMPOTENT: Self = Self {
        read_only: false,
        destructive: false,
        idempotent: true,
        open_world: false,
    };

    const NON_DESTRUCTIVE: Self = Self {
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    };

    const MUTATE_IDEMPOTENT: Self = Self {
        read_only: false,
        destructive: true,
        idempotent: true,
        open_world: false,
    };

    const MUTATE: Self = Self {
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    };

    const MUTATE_OPEN: Self = Self {
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: true,
    };

    fn json(self) -> Value {
        json!({
            "readOnlyHint": self.read_only,
            "destructiveHint": self.destructive,
            "idempotentHint": self.idempotent,
            "openWorldHint": self.open_world,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Argument {
    pub name: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub default: Option<DefaultValue>,
    pub bounds: Bounds,
}

#[derive(Clone, Copy, Debug)]
pub struct Tool {
    pub name: &'static str,
    pub about: &'static str,
    pub arguments: &'static [Argument],
    pub before: &'static [Before],
    pub loading: ToolLoading,
    pub annotations: Annotations,
    pub unattended: Unattended,
    pub replay: Replay,
    pub requires: Requires,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unattended {
    Allowed,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replay {
    RunsAgain,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requires {
    Nothing,
    Gateway,
    GatewayFor(&'static [&'static str]),
}

pub type Now = fn(Value) -> Result<Value, &'static str>;

#[derive(Clone, Copy, Debug)]
pub struct Before {
    pub name: &'static str,
    pub now: Now,
}

const fn renamed(name: &'static str) -> Before {
    Before { name, now: Ok }
}

fn offer_as_suggest(mut arguments: Value) -> Result<Value, &'static str> {
    let Some(all) = arguments.as_object_mut() else {
        return Ok(arguments);
    };
    all.entry("ask").or_insert(Value::Bool(true));
    all.entry("subthread").or_insert(Value::Bool(false));
    Ok(arguments)
}

const fn argument(name: &'static str, kind: Kind, about: &'static str) -> Argument {
    Argument {
        name,
        about,
        kind,
        required: false,
        default: None,
        bounds: Bounds::NONE,
    }
}

const fn text(name: &'static str, about: &'static str) -> Argument {
    argument(name, Kind::Text, about)
}

impl Argument {
    const fn required(self) -> Self {
        Self {
            required: true,
            ..self
        }
    }

    const fn default_flag(self, value: bool) -> Self {
        Self {
            default: Some(DefaultValue::Flag(value)),
            ..self
        }
    }

    const fn default_number(self, value: i64) -> Self {
        Self {
            default: Some(DefaultValue::Number(value)),
            ..self
        }
    }

    const fn default_text(self, value: &'static str) -> Self {
        Self {
            default: Some(DefaultValue::Text(value)),
            ..self
        }
    }

    const fn range(self, min: i64, max: i64) -> Self {
        Self {
            bounds: Bounds {
                min: Some(min),
                max: Some(max),
                ..self.bounds
            },
            ..self
        }
    }

    const fn min(self, min: i64) -> Self {
        Self {
            bounds: Bounds {
                min: Some(min),
                ..self.bounds
            },
            ..self
        }
    }

    const fn items_range(self, min_items: usize, max_items: usize) -> Self {
        Self {
            bounds: Bounds {
                min_items: Some(min_items),
                max_items: Some(max_items),
                ..self.bounds
            },
            ..self
        }
    }

    const fn min_items(self, min_items: usize) -> Self {
        Self {
            bounds: Bounds {
                min_items: Some(min_items),
                ..self.bounds
            },
            ..self
        }
    }

    const fn max_items(self, max_items: usize) -> Self {
        Self {
            bounds: Bounds {
                max_items: Some(max_items),
                ..self.bounds
            },
            ..self
        }
    }

    const fn max_length(self, max_length: usize) -> Self {
        Self {
            bounds: Bounds {
                max_length: Some(max_length),
                ..self.bounds
            },
            ..self
        }
    }

    const fn item_min(self, item_min: i64) -> Self {
        Self {
            bounds: Bounds {
                item_min: Some(item_min),
                ..self.bounds
            },
            ..self
        }
    }

    fn schema(&self) -> Value {
        let kind = match self.kind {
            Kind::Text | Kind::OneOf(_) => "string",
            Kind::List | Kind::Numbers | Kind::Steps => "array",
            Kind::Number => "integer",
            Kind::Flag => "boolean",
            Kind::Object => "object",
        };
        let mut schema = json!({"type": kind, "description": self.about});
        match self.kind {
            Kind::OneOf(all) => schema["enum"] = json!(all),
            Kind::List => schema["items"] = json!({"type": "string"}),
            Kind::Numbers => {
                let mut items = json!({"type": "integer"});
                if let Some(min) = self.bounds.item_min {
                    items["minimum"] = json!(min);
                }
                schema["items"] = items;
            }
            Kind::Steps => {
                let status = ["pending", "in_progress", "completed"];
                schema["items"] = json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "content": {
                            "type": "string",
                            "description": "Step description (at most 7 words)",
                        },
                        "status": {
                            "type": "string",
                            "enum": status,
                            "description": "Step status",
                        },
                    },
                    "required": ["content", "status"],
                });
            }
            _ => {}
        }
        if let Some(min) = self.bounds.min {
            schema["minimum"] = json!(min);
        }
        if let Some(max) = self.bounds.max {
            schema["maximum"] = json!(max);
        }
        if let Some(min_items) = self.bounds.min_items {
            schema["minItems"] = json!(min_items);
        }
        if let Some(max_items) = self.bounds.max_items {
            schema["maxItems"] = json!(max_items);
        }
        if let Some(max_length) = self.bounds.max_length {
            schema["maxLength"] = json!(max_length);
        }
        match self.default {
            Some(DefaultValue::Flag(value)) => schema["default"] = json!(value),
            Some(DefaultValue::Number(value)) => schema["default"] = json!(value),
            Some(DefaultValue::Text(value)) => schema["default"] = json!(value),
            None => {}
        }
        schema
    }
}

impl Tool {
    fn schema(&self, meta: impl Fn(ToolLoading) -> Option<Map<String, Value>>) -> Value {
        let all = self.arguments.iter();
        let properties: Map<_, _> = all.map(|one| (one.name.to_owned(), one.schema())).collect();
        let required: Vec<_> = self.arguments.iter().filter(|one| one.required).collect();
        let required: Vec<_> = required.iter().map(|one| one.name).collect();
        let schema = json!({
            "type": "object",
            "additionalProperties": false,
            "properties": properties,
            "required": required,
        });
        let mut tool = json!({
            "name": self.name,
            "description": self.about,
            "inputSchema": schema,
            "annotations": self.annotations.json(),
        });
        if let Some(extra) = meta(self.loading).filter(|extra| !extra.is_empty()) {
            tool["_meta"] = Value::Object(extra);
        }
        tool
    }
}

const THREAD: Argument = text(
    "thread",
    "Thread branch name (from thread_list), link, ID prefix, or PR (e.g. #482)",
)
.required();

const ITS_PROJECT: Argument = text(
    "project",
    "Project name or repo (from project_list), \"chats\", or a Space name if not yours. Optional \
     for links, full IDs, or from a Space",
);

const IN_PROJECT: Argument = text(
    "project",
    "Project name or repo (from project_list), \"chats\", or a Space name to query instead of \
     yours",
);

const FILES: Argument = argument(
    "files",
    Kind::List,
    "Paths of untracked files to share (e.g. build output). Delivered across devices",
);

const PAGE_FILE: Argument = text("file", "Path to an HTML file instead of inline html");

const START_IN: Argument = text(
    "project",
    "Target project name or repo (from project_list) instead of yours. Starts from its default \
     branch; commits stay there",
);

const FOR_PROJECT: Argument = text(
    "project",
    "Target project name or repo (from project_list) if not yours",
);

const OTHER_PROJECT: Argument = text(
    "project",
    "Target project name or repo (from project_list) if not yours. Starts from its default branch",
);

pub const INSTRUCTIONS: &str = "You're working in meh, in a git worktree made for this thread. \
Nobody is watching live, so carry on by yourself. Commit your work to its branch as you go, unless \
told not to. How it lands is up to the person and the project's instructions; if they don't say, \
don't push to the default branch—open a pull request with `pr_open`. Only when a decision is \
genuinely the person's to make, ask with `user_ask`. To wait for CI, reviews, unrelated threads, \
or time, use `wait`.\n\n\
If told to push to the default branch, rebase onto it and push from this worktree. Answers to \
`user_ask` arrive as messages. Subthreads you start wake you automatically on finish, failure, or \
questions; end your turn when nothing else is left. After `wait`, end your turn—never poll or \
sleep.\n\n\
Whenever you'll edit files or run multiple commands, call `plan_update` alongside your first tool \
call. If the person asks for something unrelated to this thread or belonging in another project, \
call `thread_suggest` with `ask: true` first and nothing else (check `project_list`, not files on \
disk). When they ask to add, turn on or connect something, such as skills from a repository, or if \
they have something for a service, they usually mean meh's extensions, connectors and skills, not \
code or files to copy into the project: start with `settings_read`, before you look at a \
repository. So does anything else in meh itself.";

pub const CHAT_INSTRUCTIONS: &str = "You're working in meh, in a chat: a thread that belongs to no \
project. It has a folder of its own, which starts empty. Nobody is watching live, so carry on by \
yourself. Put files you make in that folder and say which ones matter; don't commit them or open \
a pull request (meh keeps them with the chat and cleans them up after archival). Only when a \
decision is genuinely the person's to make, ask with `user_ask`. To wait for time or unrelated \
threads, use `wait`.\n\n\
Answers to `user_ask` arrive as messages. Subthreads you start wake you automatically on finish, \
failure, or questions; end your turn when nothing else is left. After `wait`, end your turn—never \
poll or sleep.\n\n\
Whenever you'll edit files or run multiple commands, call `plan_update` alongside your first tool \
call. In a chat the person can change topics freely; use `thread_suggest` with `ask: true` only \
for work belonging in one of their projects (`project_list`). When they ask to add, turn on or \
connect something, such as skills from a repository, or if they have something for a service, they \
usually mean meh's extensions, connectors and skills, not code or files to copy: start with \
`settings_read`, before you look at a repository. So does anything else in meh itself.";

pub const SPACE_INSTRUCTIONS: &str = "You're working in meh, in a Space: a long-lived coordinator \
thread with a persistent folder. Nobody is watching live, so carry on autonomously. Read \
`AGENTS.md` and `MEMORY.md` first, and keep `MEMORY.md` short and current. Act like a concise \
bot: keep replies brief (status, decisions, blockers, links), put long writeups in `files/`, \
and run work in topic subthreads (`thread_start`, reuse via `thread_send`). Ask the person with \
`user_ask` only when a decision is genuinely theirs.\n\n\
`AGENTS.md` has the Space brief, linked projects, and delegation rules (including `meh_artifacts` \
and `file_show`). Subthreads read text in `files/` via `space_file_read`; \
pass binaries or inputs outside `files/` via `files`. Answers to `user_ask` arrive as messages. \
Subthreads wake you automatically on finish, failure, or questions—end your turn once they're \
running, and never poll or sleep. Use `wait` for unrelated threads or timers, then end your \
turn.\n\n\
Whenever you'll edit files or run multiple commands, call `plan_update` alongside your first tool \
call. The person can change topics freely in a Space, so go along with it and never call \
`thread_suggest` with `ask: true`. When they ask to add, turn on or connect something, such as \
skills from a repository, or if they have something for a service, they usually mean meh's \
extensions, connectors and skills, not code or files to copy: start with `settings_read`, before \
you look at a repository. So does anything else in meh itself.";

const LONGEST_ABOUT: usize = 219;
const LONGEST_ARG_ABOUT: usize = 220;

const _: () = {
    let mut at = 0;
    while at < TOOLS.len() {
        assert!(TOOLS[at].about.len() <= LONGEST_ABOUT, "{}", TOOLS[at].name);
        let mut arg = 0;
        while arg < TOOLS[at].arguments.len() {
            assert!(
                TOOLS[at].arguments[arg].about.len() <= LONGEST_ARG_ABOUT,
                "{}",
                TOOLS[at].name
            );
            arg += 1;
        }
        at += 1;
    }
};

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "plan_update",
        about: "Keep the plan shown to the person updated. Send with your first tool call whenever \
                editing files or running multiple commands, and as steps change. Always call \
                alongside another tool.",
        arguments: &[
            argument(
                "items",
                Kind::Steps,
                "Full plan in order (1-12 steps, <=7 words each, one in_progress). Replaces the \
                 current plan; don't combine with advance/done/start",
            )
            .items_range(1, 12),
            argument(
                "scope",
                Kind::OneOf(&["first_task", "continuation", "new_task"]),
                "Required with items. first_task: nothing done yet. new_task: unrelated work \
                 (call thread_suggest with ask: true first). continuation: follow-up, next \
                 iteration, or unsure",
            ),
            argument(
                "advance",
                Kind::Flag,
                "Mark the in_progress step completed and start the next. Leave the last step \
                 in_progress (finished at turn end). Don't combine with items/done/start",
            ),
            argument(
                "done",
                Kind::Numbers,
                "1-based step numbers to mark completed",
            )
            .min_items(1)
            .item_min(1),
            argument(
                "start",
                Kind::Number,
                "1-based step number to mark in_progress",
            )
            .min(1),
        ],
        before: &[],
        loading: ToolLoading::Eager,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "thread_suggest",
        about: "Suggest another thread (subthread or top-level). Shows a card the person can \
                start while you continue, or set ask: true to ask first before doing an \
                unrelated, cross-project, or split-off request.",
        arguments: &[
            text("title", "Work title in a few words, starting with a verb").required(),
            text(
                "prompt",
                "Self-contained prompt with relevant files and done criteria. New threads cannot \
                 see this conversation",
            )
            .required(),
            argument(
                "subthread",
                Kind::Flag,
                "true for a subthread below this one (follow-ups and related work), false for an \
                 independent top-level thread (unrelated tasks)",
            )
            .required(),
            text(
                "why",
                "1-2 sentences: what you noticed and what the thread would do (required unless \
                 ask is true)",
            ),
            argument(
                "ask",
                Kind::Flag,
                "Set true before any other work when the person asks for a new_task, cross-project \
                 work, or an explicit split-off. Returns immediately; end your turn",
            ),
            OTHER_PROJECT,
        ],
        before: &[Before {
            name: "thread_offer",
            now: offer_as_suggest,
        }],
        loading: ToolLoading::Eager,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::GatewayFor(&["project"]),
    },
    Tool {
        name: "thread_unsuggest",
        about: "Withdraw an open suggestion from thread_suggest that was handled here or is no \
                longer needed.",
        arguments: &[text("title", "Title of the suggestion to withdraw").required()],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::NON_DESTRUCTIVE_IDEMPOTENT,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "thread_start",
        about: "Start a subthread in its own worktree branched from your last commit (or another \
                project's default branch). Commit first if it needs your changes. Wakes you \
                automatically on finish, failure, or question.",
        arguments: &[
            text(
                "prompt",
                "Self-contained instructions for the subthread. It cannot see this conversation",
            )
            .required(),
            text("title", "Short title in a few words"),
            text(
                "profile",
                "Profile name from profile_list (defaults to yours)",
            ),
            text(
                "model",
                "Model ID from profile_list (defaults to yours, or the profile's default if \
                 profile changes)",
            ),
            text(
                "effort",
                "Effort level from profile_list for the model (defaults to yours, or the model's \
                 default)",
            ),
            text(
                "on",
                "Device name, tag (e.g. gpu), or \"anywhere\" (picks a healthy online device \
                 with room). Defaults to this device; check device_list first",
            ),
            FILES,
            START_IN,
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::MUTATE_OPEN,
        unattended: Unattended::Refused,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "project_list",
        about: "List accessible projects and their repositories. Check before targeting another \
                project with thread_* or profile_list/device_list.",
        arguments: &[],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "device_list",
        about: "List devices that can run a subthread with load, hardware, profiles, and tags \
                (e.g. gpu for CUDA/ROCm). Check before thread_start; avoid devices with a \
                non-empty low array.",
        arguments: &[
            text("tag", "Filter to devices with this tag (e.g. gpu)"),
            FOR_PROJECT,
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "profile_list",
        about: "List profiles usable for subthreads: agent, devices, remaining usage quota, \
                models, and efforts. Check before passing profile/model/effort to thread_start; \
                avoid exhausted profiles.",
        arguments: &[FOR_PROJECT],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "thread_send",
        about: "Send a message to another thread (waking it if idle), including in another \
                project. Own subthreads wake you when done; for unrelated threads use wait. To \
                answer a question, use thread_answer.",
        arguments: &[
            THREAD,
            text("message", "Message text to send").required(),
            FILES,
            ITS_PROJECT,
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::MUTATE_OPEN,
        unattended: Unattended::Refused,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "wait",
        about: "Pause until CI checks, a PR review, a GitHub URL, a connector's event, an \
                unrelated thread, or a duration completes. Own subthreads wake you \
                automatically. Returns immediately; end your turn instead of polling.",
        arguments: &[
            argument(
                "on",
                Kind::List,
                "Targets: \"checks\" (PR or last push), \"review\", GitHub run/commit/PR URL, or \
                 unrelated thread branch/link/ID. Omit for a timer",
            )
            .min_items(1),
            argument(
                "event",
                Kind::Object,
                "A connector's event from event_list: {\"connector\": \"…\", \"name\": \"…\", \
                 \"arguments\": {…}}, with arguments as its input_schema says",
            ),
            text(
                "why",
                "Short label for a timer or single GitHub URL wait (e.g. \"Apple to notarize\"). \
                 Ignored for checks/review/thread/event waits",
            )
            .max_length(120),
            text(
                "deadline",
                "Max wait duration, e.g. 30m, 2h, 1h30m (default 1h, max 24h). Replaces any prior \
                 timer wait",
            ),
        ],
        before: &[],
        loading: ToolLoading::Eager,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Refused,
        replay: Replay::RunsAgain,
        requires: Requires::GatewayFor(&["on", "event"]),
    },
    Tool {
        name: "event_list",
        about: "List events of this thread's connectors that wait can wait for, such as a new \
                comment, each with the arguments it takes. Use one with wait's event instead of \
                polling a connector's tools.",
        arguments: &[
            text("connector", "Only this connector's events"),
            text("name", "Only the event with this name"),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "thread_read",
        about: "Read a thread's state, messages, changed files, and any pending question \
                (including in another project). Fetches commits as a local branch for \
                same-project threads on another device.",
        arguments: &[
            THREAD,
            argument(
                "limit",
                Kind::Number,
                "Number of messages to return (1-20, default 3)",
            )
            .range(1, 20)
            .default_number(3),
            argument(
                "at",
                Kind::Number,
                "Message seq number (from thread_search or thread_read) to center the window on \
                 instead of latest",
            )
            .min(1),
            argument(
                "text_offset",
                Kind::Number,
                "Byte offset into the message at `at` to continue reading truncated text \
                 (requires at)",
            )
            .min(0),
            ITS_PROJECT,
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::NON_DESTRUCTIVE_IDEMPOTENT,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "thread_search",
        about: "Search open and archived threads (messages, answers, commands, changed files, \
                PRs), newest first. Pass words, file, or both.",
        arguments: &[
            text(
                "words",
                "Space-separated search terms (all must match, prefix matching supported). \
                 Required if file is omitted",
            ),
            text(
                "file",
                "Path substring of a changed file to filter by. Required if words is omitted",
            ),
            argument(
                "scope",
                Kind::OneOf(&["project", "chats", "spaces", "all"]),
                "\"project\" (default in a project), \"chats\", \"spaces\", or \"all\" (default \
                 in a Space)",
            ),
            IN_PROJECT,
            argument(
                "limit",
                Kind::Number,
                "Max matching threads to return (1-20, default 20)",
            )
            .range(1, 20)
            .default_number(20),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "thread_list",
        about: "List open subthreads, project threads, standalone chats, spaces, or all \
                accessible threads, with their identifiers and states. For archived threads, use \
                thread_search.",
        arguments: &[
            argument(
                "scope",
                Kind::OneOf(&["children", "project", "chats", "spaces", "all"]),
                "\"children\" (your subthreads, default), \"project\", \"chats\", \"spaces\", or \
                 \"all\". Defaults to \"project\" with project, or \"all\" with device",
            ),
            IN_PROJECT,
            text(
                "device",
                "Filter to threads running on this device (name or ID)",
            ),
            argument(
                "limit",
                Kind::Number,
                "Max threads to return, most recently active first (1-100, default 50)",
            )
            .range(1, 100)
            .default_number(50),
            argument(
                "offset",
                Kind::Number,
                "Skip this many threads for pagination (default 0)",
            )
            .min(0)
            .default_number(0),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "thread_adopt",
        about: "Take ownership of an open thread or standalone chat (and its subthreads) so its \
                results and questions come to you. Only use when the person asks you to \
                coordinate it. To message a thread, use thread_send.",
        arguments: &[THREAD, ITS_PROJECT],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::MUTATE_IDEMPOTENT,
        unattended: Unattended::Refused,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "thread_stop",
        about: "Stop a running subthread and its background processes. Holds the subthread \
                without deleting or archiving it; use thread_update to archive.",
        arguments: &[THREAD],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::MUTATE_IDEMPOTENT,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "thread_answer",
        about: "Answer a direct subthread's pending question on behalf of the person. Only call \
                if you know the answer from your task or context; otherwise leave it for the \
                person.",
        arguments: &[
            THREAD,
            text(
                "question",
                "Question ID from the subthread wake-up message or thread_read",
            )
            .required(),
            text("answer", "Selected choice text or a freeform answer").required(),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::MUTATE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "thread_update",
        about: "Rename this thread or a subthread, or archive a finished subthread after taking \
                in its work (bottom-up, one at a time). Cannot archive your own thread.",
        arguments: &[
            text(
                "thread",
                "Subthread branch name, link, ID prefix, or PR (e.g. #482). Omit to rename your \
                 own thread (required for archive)",
            ),
            text("title", "New short title. Mutually exclusive with archive"),
            argument(
                "archive",
                Kind::Flag,
                "Set true to archive the subthread (worktree removed after 1h; commits and \
                 history stay). Mutually exclusive with title",
            ),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::MUTATE_IDEMPOTENT,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "user_ask",
        about: "Ask the person to make a decision only they can make. Shown when your turn ends; \
                their answer arrives as a message. For passwords or API keys, use user_secret.",
        arguments: &[
            text(
                "question",
                "Short question as the first paragraph, followed by self-contained Markdown \
                 context (the person may read only this)",
            )
            .required(),
            argument("choices", Kind::List, "Optional list of up to 9 choices").max_items(9),
            argument(
                "pick",
                Kind::Number,
                "1-based index of your recommended choice (requires choices)",
            )
            .range(1, 9),
        ],
        before: &[],
        loading: ToolLoading::Eager,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "user_secret",
        about: "Request a temporary password or API key from the person. Shown at turn end; the \
                reply gives the temp file path. Never print the secret (command output is \
                persisted).",
        arguments: &[
            text(
                "name",
                "Secret identifier, e.g. STRIPE_API_KEY (letters, digits, and _)",
            )
            .required(),
            text(
                "why",
                "1-2 sentences explaining why it's needed and where to find it (max 500 chars)",
            )
            .required()
            .max_length(500),
            argument(
                "minutes",
                Kind::Number,
                "Lifetime in minutes before meh deletes it (1-1440, default 60)",
            )
            .range(1, 1440)
            .default_number(60),
        ],
        before: &[],
        loading: ToolLoading::Eager,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "user_reply",
        about: "Send verbatim Markdown mid-turn (e.g. a draft or snippet) while you continue \
                working. Not for progress updates or your final reply (write those normally). To \
                ask a question, use user_ask.",
        arguments: &[text("message", "Markdown content shown verbatim to the person").required()],
        before: &[],
        loading: ToolLoading::Eager,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "user_notify",
        about: "Post a compact one-line status milestone in the timeline without pausing. For \
                verbatim text or drafts, use user_reply; for questions, use user_ask.",
        arguments: &[text("message", "One-line status note").required()],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "goal_update",
        about: "Report progress on a named goal meh gave you (never invent a goal name). While a \
                goal stays open, meh starts another turn each time yours ends.",
        arguments: &[
            text("goal", "Exact goal name given by meh").required(),
            argument(
                "status",
                Kind::OneOf(&["met", "blocked", "dropped"]),
                "met: verified complete. blocked: only the person can unblock. dropped: only \
                 after the person asked to drop it",
            )
            .required(),
            text(
                "note",
                "1-2 sentences for the person: proof of completion, what you need, or why \
                 dropped (max 1000 chars)",
            )
            .required()
            .max_length(1000),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::NON_DESTRUCTIVE_IDEMPOTENT,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "html_check",
        about: "Render an HTML page off-screen to inspect screenshots, dimensions, overflow, and \
                console errors before calling html_show. Only you see the output; don't start a \
                browser/server for this.",
        arguments: &[
            text(
                "html",
                "Self-contained HTML (inline CSS/JS, no external loads, srcdoc for iframes, avoid \
                 vh). Mutually exclusive with file",
            ),
            PAGE_FILE,
            argument(
                "width",
                Kind::Number,
                "Viewport width in px (240-1600, default 700; phone is 360)",
            )
            .range(240, 1600)
            .default_number(700),
            argument(
                "theme",
                Kind::OneOf(&["dark", "light"]),
                "Theme to preview (dark or light, default dark)",
            )
            .default_text("dark"),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "html_show",
        about: "Display a self-contained HTML page inline in the conversation (diagram, chart, \
                mockup, interactive widget). Verify with html_check first. Put Markdown and \
                tables in your reply.",
        arguments: &[
            text(
                "html",
                "Inline HTML/CSS/JS (no external URLs; srcdoc for iframes; ~700px wide, avoid \
                 vh). Theme vars: --text, --quiet, --line, --raise-2, --news, --needs-you, \
                 --failed, --open, --series-1..8. Mutually exclusive with file",
            ),
            PAGE_FILE,
            text("title", "Short title for the page"),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "file_show",
        about: "Deliver files inline in the conversation (Markdown reports, images, video, \
                .glb 3D models, CSV, JSON, code, audio; max 50 MB/call). Markdown links open \
                sibling files included in the same call.",
        arguments: &[
            argument("files", Kind::List, "Paths of files to deliver together")
                .required()
                .min_items(1),
            text("title", "Short delivery label (e.g. Critic report)"),
        ],
        before: &[renamed("image_show")],
        loading: ToolLoading::Default,
        annotations: Annotations::NON_DESTRUCTIVE,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "page_open",
        about: "Open an HTTP(S) URL or local dev server port in a tab beside the conversation. \
                For local dev servers, listen on $PORT first. For static self-contained HTML, \
                use html_show.",
        arguments: &[
            text("url", "http(s):// URL or local port number (e.g. \"3000\")").required(),
            text("title", "Short tab title"),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations {
            open_world: true,
            ..Annotations::NON_DESTRUCTIVE_IDEMPOTENT
        },
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Nothing,
    },
    Tool {
        name: "panel_list",
        about: "List open panels beside the conversation (terminal, live screens, and extension \
                panels). Use panel_read with a returned name to inspect one.",
        arguments: &[],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "panel_read",
        about: "Inspect a panel beside the conversation as the person sees it (text truncated to \
                20,000 chars, plus screenshot for live screens). Get names from panel_list.",
        arguments: &[text("panel", "Panel name from panel_list").required()],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "settings_read",
        about: "Start here when they ask for an extension, a connector, an MCP server, skills, or \
                speech-to-text words. Says what meh has and can change. Never clone or copy one \
                yourself.",
        arguments: &[text(
            "about",
            "What it's about: extensions, connectors, skills or words",
        )
        .required()],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "settings_change",
        about: "Change something in meh itself, such as speech-to-text words or installing an \
                extension. Changes that need a yes show a button in this thread (end your turn \
                after asking); others apply at once.",
        arguments: &[
            text("change", "Its name, from settings_read").required(),
            argument(
                "with",
                Kind::Object,
                "The values settings_read lists for it",
            )
            .required(),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::MUTATE,
        unattended: Unattended::Refused,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "extension_try",
        about: "Scaffold, test, and preview a new meh extension beside this thread (to install an \
                existing one, use settings_read). First call creates a starter; later calls run \
                tests and report output/errors.",
        arguments: &[text(
            "folder",
            "Relative folder path in this thread's workspace (e.g. coverage). Leaf name must be \
             lowercase letters, digits, and hyphens",
        )
        .required()],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::MUTATE,
        unattended: Unattended::Allowed,
        replay: Replay::Refused,
        requires: Requires::Gateway,
    },
    Tool {
        name: "skill_load",
        about: "Load a skill's instructions and read-only files directory before following it. \
                Call when a skill, connector, or the person names one you don't have.",
        arguments: &[text(
            "skill",
            "Full skill name (e.g. sentry:debug-issue) or connector URI (e.g. \
             sentry:skill://debug-issue/SKILL.md)",
        )
        .required()],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "skill_list",
        about: "List or search enabled skills from connectors and repositories (paginated). Load \
                a skill with skill_load; disabled skills can still be requested by full name.",
        arguments: &[
            text(
                "search",
                "Space-separated words matching skill name, source, or description",
            ),
            text(
                "cursor",
                "Pagination cursor from a previous skill_list response (keep the same search if \
                 filtering)",
            ),
        ],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations::READ_ONLY,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "pr_open",
        about: "Push this thread's branch and open a pull request, or push commits to its \
                existing open PR (leaving title, body, and draft state unchanged). Uses the \
                person's GitHub sign-in.",
        arguments: &[
            text(
                "title",
                "Concise PR title (required when opening a new PR; ignored if one is already open)",
            ),
            text(
                "body",
                "PR description in Markdown (required when opening a new PR; ignored if one is \
                 already open)",
            ),
            argument(
                "draft",
                Kind::Flag,
                "Open as a draft PR (default true; set false when ready for review)",
            )
            .default_flag(true),
        ],
        before: &[],
        loading: ToolLoading::Eager,
        annotations: Annotations::MUTATE_OPEN,
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
    Tool {
        name: "pr_status",
        about: "Read this thread's pull request state, checks, reviews, and unresolved comments \
                (cached up to 1m). For other PRs or GitHub tasks, use gh if available.",
        arguments: &[argument(
            "number",
            Kind::Number,
            "PR number (e.g. 482) if this thread has multiple PRs. Defaults to the current \
             branch's PR",
        )
        .min(1)],
        before: &[],
        loading: ToolLoading::Default,
        annotations: Annotations {
            open_world: true,
            ..Annotations::READ_ONLY
        },
        unattended: Unattended::Allowed,
        replay: Replay::RunsAgain,
        requires: Requires::Gateway,
    },
];

pub fn definitions() -> Value {
    TOOLS.iter().map(|tool| tool.schema(|_| None)).collect()
}

pub fn definitions_for(device: &dyn OnDevice) -> Value {
    TOOLS
        .iter()
        .map(|tool| tool.schema(|loading| device.tool_meta(loading)))
        .collect()
}

pub fn tool_named(name: &str) -> Option<&'static Tool> {
    TOOLS
        .iter()
        .find(|tool| tool.name == name || tool.before.iter().any(|before| before.name == name))
}

pub fn requires_gateway(name: &str, arguments: &Value) -> bool {
    match tool_named(name).map(|tool| tool.requires) {
        Some(Requires::Gateway) => true,
        Some(Requires::GatewayFor(any)) => as_now(name, arguments.clone())
            .is_ok_and(|(_, arguments)| any.iter().any(|its| is_given(&arguments[*its]))),
        Some(Requires::Nothing) | None => false,
    }
}

fn is_given(argument: &Value) -> bool {
    match argument {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(all) => !all.is_empty(),
        _ => true,
    }
}

pub fn as_now(name: &str, arguments: Value) -> Result<(&str, Value), &'static str> {
    let before = |tool: &'static Tool| {
        let mut all = tool.before.iter();
        all.find(|before| before.name == name)
            .map(|before| (tool.name, before.now))
    };
    match TOOLS.iter().find_map(before) {
        Some((name, now)) => Ok((name, now(arguments)?)),
        None if name == "wait" => Ok((name, waits_as_now(arguments))),
        None if name == "pr_open" => Ok((name, pr_open_as_now(arguments)?)),
        None => Ok((name, arguments)),
    }
}

fn pr_open_as_now(mut arguments: Value) -> Result<Value, &'static str> {
    let Some(all) = arguments.as_object_mut() else {
        return Ok(arguments);
    };
    if let Some(ready) = all.get("ready") {
        let ready = match ready {
            Value::Null => None,
            Value::Bool(ready) => Some(*ready),
            _ => return Err("ready must be a boolean"),
        };
        all.remove("ready");
        if let Some(ready) = ready
            && !all.contains_key("draft")
        {
            all.insert("draft".to_owned(), json!(!ready));
        }
    }
    Ok(arguments)
}

fn waits_as_now(mut arguments: Value) -> Value {
    let Some(all) = arguments.as_object_mut() else {
        return arguments;
    };
    let (what, threads) = (all.remove("for"), all.remove("threads"));
    let on = match what.as_ref().and_then(Value::as_str) {
        Some(one @ ("checks" | "review")) => Some(json!([one])),
        Some("time") => None,
        _ => threads,
    };
    match (all.get_mut("on"), on) {
        (Some(one), _) if one.is_string() => *one = json!([one.take()]),
        (None, Some(on)) => {
            all.insert("on".to_owned(), on);
        }
        _ => {}
    }
    arguments
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn a_tool_requires_the_gateway_only_for_what_it_asks_of_it() {
        let requires = |name, arguments| requires_gateway(name, &arguments);
        assert!(requires("thread_list", json!({})));
        assert!(!requires("user_ask", json!({"question": "Which?"})));
        assert!(!requires("wait", Value::Null));
        assert!(!requires("wait", json!({"deadline": "5m", "on": []})));
        assert!(requires("wait", json!({"on": ["checks"]})));
        assert!(requires("wait", json!({"for": "checks"})), "an older way");
        assert!(requires("wait", json!({"event": {"connector": "acme"}})));
        assert!(!requires("thread_suggest", json!({"project": " "})));
        assert!(requires("thread_suggest", json!({"project": "web"})));
    }

    #[test]
    fn the_site_lists_every_tool_and_no_other() {
        let page =
            include_str!("../../../../web/site/src/content/docs/docs/agent-tools.mdx").lines();
        let named = page.filter_map(|line| line.strip_prefix("### `")?.strip_suffix('`'));
        let listed: BTreeSet<_> = named.collect();
        let ours: BTreeSet<_> = TOOLS.iter().map(|tool| tool.name).collect();
        assert_eq!(listed, ours);
    }

    #[test]
    fn tool_docs_metadata_matches_definitions() {
        let argument = |arg: &Argument| {
            let (kind, values, shape) = match arg.kind {
                Kind::Text => ("string", None, None),
                Kind::OneOf(all) => ("enum", Some(all), None),
                Kind::List => ("string[]", None, None),
                Kind::Numbers => ("integer[]", None, None),
                Kind::Steps => (
                    "step[]",
                    None,
                    Some("{ content: string, status: pending | in_progress | completed }[]"),
                ),
                Kind::Number => ("integer", None, None),
                Kind::Flag => ("boolean", None, None),
                Kind::Object => ("object", None, None),
            };
            let mut item = json!({
                "name": arg.name,
                "kind": kind,
                "required": arg.required,
                "about": arg.about,
            });
            if let Some(values) = values {
                item["values"] = json!(values);
            }
            if let Some(shape) = shape {
                item["shape"] = json!(shape);
            }
            item
        };
        let tools: Vec<_> = TOOLS
            .iter()
            .map(|tool| {
                let arguments: Vec<_> = tool.arguments.iter().map(argument).collect();
                json!({
                    "name": tool.name,
                    "about": tool.about,
                    "arguments": arguments,
                })
            })
            .collect();
        let tools = json!({"tools": tools});
        let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../web/site/src/docs/tools.json");
        if std::env::var_os("MEH_WRITE_TYPES").is_some() {
            let rendered = serde_json::to_string_pretty(&tools).unwrap();
            std::fs::write(&path, rendered + "\n").unwrap();
        }
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved, tools, "run mise types after changing agent tools");
    }

    #[test]
    fn a_name_from_before_still_works_and_nobody_is_told_of_it() {
        let listed = definitions().to_string();
        let all = || TOOLS.iter().flat_map(|tool| tool.before);
        assert!(all().count() > 0);
        for before in all() {
            assert!(!listed.contains(&format!("\"{}\"", before.name)));
            assert!(TOOLS.iter().all(|tool| tool.name != before.name));
        }
        let files = json!({"files": ["dot.gif"]});
        assert_eq!(
            as_now("image_show", files.clone()),
            Ok(("file_show", files))
        );
        assert_eq!(
            as_now(
                "thread_offer",
                json!({"title": "Fix it", "prompt": "Fix it now"})
            ),
            Ok((
                "thread_suggest",
                json!({"title": "Fix it", "prompt": "Fix it now", "ask": true, "subthread": false})
            ))
        );
        assert_eq!(as_now("wait", json!({})), Ok(("wait", json!({}))));
    }

    #[test]
    fn pr_open_ready_translates_to_draft() {
        assert_eq!(
            as_now("pr_open", json!({"title": "A", "body": "B", "ready": true})),
            Ok((
                "pr_open",
                json!({"title": "A", "body": "B", "draft": false})
            ))
        );
        assert_eq!(
            as_now(
                "pr_open",
                json!({"title": "A", "body": "B", "ready": false})
            ),
            Ok(("pr_open", json!({"title": "A", "body": "B", "draft": true})))
        );
        assert_eq!(
            as_now(
                "pr_open",
                json!({"title": "A", "body": "B", "draft": false, "ready": false})
            ),
            Ok((
                "pr_open",
                json!({"title": "A", "body": "B", "draft": false})
            ))
        );
        assert!(
            as_now(
                "pr_open",
                json!({"title": "A", "body": "B", "ready": "true"})
            )
            .is_err()
        );
    }

    #[test]
    fn a_wait_asked_for_the_way_it_was_before_still_works() {
        let is = |before: Value, now: Value| {
            assert_eq!(
                as_now("wait", before.clone()),
                Ok(("wait", now)),
                "{before}"
            );
        };
        is(
            json!({"for": "threads", "threads": ["a", "b"], "deadline": "2h"}),
            json!({"on": ["a", "b"], "deadline": "2h"}),
        );
        is(json!({"threads": ["a"]}), json!({"on": ["a"]}));
        is(json!({"for": "checks"}), json!({"on": ["checks"]}));
        is(json!({"for": "review"}), json!({"on": ["review"]}));
        is(json!({"for": "time", "minutes": 5}), json!({"minutes": 5}));
        is(json!({"on": "checks"}), json!({"on": ["checks"]}));
        let now = json!({"on": ["a"], "why": "it", "deadline": "5m"});
        is(now.clone(), now);
    }

    #[test]
    fn what_matters_most_comes_before_codex_may_stop_reading() {
        const CODEX_COUNTS_ON: usize = 512;
        let (first, _) = INSTRUCTIONS.split_once("\n\n").unwrap();
        assert!(first.len() <= CODEX_COUNTS_ON, "{}", first.len());
        for tool in ["pr_open", "user_ask", "wait"] {
            assert!(first.contains(&format!("`{tool}`")), "{tool}");
        }
        let (space_first, _) = SPACE_INSTRUCTIONS.split_once("\n\n").unwrap();
        assert!(
            space_first.len() <= CODEX_COUNTS_ON,
            "{}",
            space_first.len()
        );
        for part in [
            "`AGENTS.md`",
            "`MEMORY.md`",
            "`files/`",
            "`thread_start`",
            "`thread_send`",
            "`user_ask`",
        ] {
            assert!(space_first.contains(part), "{part}");
        }
        for tool in [
            "`space_file_read`",
            "`file_show`",
            "`meh_artifacts`",
            "`wait`",
            "`plan_update`",
            "`thread_suggest`",
            "`settings_read`",
        ] {
            assert!(SPACE_INSTRUCTIONS.contains(tool), "{tool}");
        }
        assert!(!SPACE_INSTRUCTIONS.contains("scope: \"space\""));
        assert!(
            SPACE_INSTRUCTIONS.contains("binaries or inputs outside `files/`"),
            "{SPACE_INSTRUCTIONS}"
        );
        assert!(!SPACE_INSTRUCTIONS.contains("Pass inputs from `files/`"));
        assert!(!SPACE_INSTRUCTIONS.contains("substantial artifacts"));
    }

    #[test]
    fn a_tool_looks_the_way_mcp_wants() {
        let all = definitions();
        let named = |name: &str| {
            let mut all = all.as_array().unwrap().iter();
            all.find(|tool| tool["name"] == name).unwrap()
        };
        let ask = named("user_ask");
        assert_eq!(ask["inputSchema"]["required"], json!(["question"]));
        assert_eq!(ask["inputSchema"]["additionalProperties"], json!(false));
        let choices = &ask["inputSchema"]["properties"]["choices"];
        assert_eq!(choices["type"], "array");
        assert_eq!(choices["items"], json!({"type": "string"}));
        assert_eq!(choices["maxItems"], json!(9));
        let wait = &named("wait")["inputSchema"]["properties"];
        assert_eq!(wait["on"]["type"], "array");
        assert_eq!(wait["on"]["minItems"], json!(1));
        assert_eq!(wait.as_object().unwrap().len(), 4);
        let pr_open = named("pr_open");
        assert_eq!(
            pr_open["inputSchema"]["properties"]["draft"]["default"],
            json!(true)
        );
        assert_eq!(pr_open["annotations"]["destructiveHint"], json!(true));
        assert_eq!(
            named("pr_status")["annotations"]["readOnlyHint"],
            json!(true)
        );
        assert!(
            all.as_array()
                .unwrap()
                .iter()
                .all(|tool| tool.get("_meta").is_none()
                    && tool["inputSchema"]["additionalProperties"] == json!(false)
                    && tool["annotations"].is_object())
        );
    }

    #[test]
    fn eager_tool_metadata_is_only_applied_where_the_harness_wants_it() {
        use meh_proto::profile::Harness;
        let expected: BTreeSet<_> = [
            "plan_update",
            "thread_suggest",
            "wait",
            "user_ask",
            "user_secret",
            "user_reply",
            "pr_open",
        ]
        .into_iter()
        .collect();
        for (harness, key) in [
            (Harness::ClaudeCode, "anthropic/alwaysLoad"),
            (Harness::Antigravity, "antigravity/alwaysLoad"),
        ] {
            let listed = definitions_for(&*crate::harness::on_device(harness));
            let marked = |tool: &&Value| tool.get("_meta") == Some(&json!({key: true}));
            let tools = listed.as_array().unwrap().iter();
            let eager: BTreeSet<_> = tools
                .filter(marked)
                .filter_map(|tool| tool["name"].as_str())
                .collect();
            assert_eq!(eager, expected, "{harness:?}");
        }
        let listed = definitions_for(&*crate::harness::on_device(Harness::Codex));
        let mut tools = listed.as_array().unwrap().iter();
        assert!(tools.all(|tool| tool.get("_meta").is_none()));
    }
}
