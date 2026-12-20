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
}

#[derive(Clone, Copy, Debug)]
pub struct Argument {
    pub name: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    pub required: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Tool {
    pub name: &'static str,
    pub about: &'static str,
    pub arguments: &'static [Argument],
}

const fn argument(name: &'static str, kind: Kind, about: &'static str) -> Argument {
    Argument {
        name,
        about,
        kind,
        required: false,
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

    fn schema(&self) -> Value {
        let kind = match self.kind {
            Kind::Text | Kind::OneOf(_) => "string",
            Kind::List | Kind::Numbers | Kind::Steps => "array",
            Kind::Number => "integer",
            Kind::Flag => "boolean",
        };
        let mut schema = json!({"type": kind, "description": self.about});
        match self.kind {
            Kind::OneOf(all) => schema["enum"] = json!(all),
            Kind::List => schema["items"] = json!({"type": "string"}),
            Kind::Numbers => schema["items"] = json!({"type": "integer"}),
            Kind::Steps => {
                let status = ["pending", "in_progress", "completed"];
                schema["items"] = json!({
                    "type": "object",
                    "properties": {
                        "content": {"type": "string"},
                        "status": {"type": "string", "enum": status},
                    },
                    "required": ["content", "status"],
                });
            }
            _ => {}
        }
        schema
    }
}

impl Tool {
    fn schema(&self) -> Value {
        let all = self.arguments.iter();
        let properties: Map<_, _> = all.map(|one| (one.name.to_owned(), one.schema())).collect();
        let required: Vec<_> = self.arguments.iter().filter(|one| one.required).collect();
        let required: Vec<_> = required.iter().map(|one| one.name).collect();
        let schema = json!({"type": "object", "properties": properties, "required": required});
        json!({"name": self.name, "description": self.about, "inputSchema": schema})
    }
}

const THREAD: Argument = text(
    "thread",
    "Its name, the start of its ID, or its pull request, such as #482",
)
.required();

const FILES: Argument = argument(
    "files",
    Kind::List,
    "Paths of files it needs that aren't in git, such as build output. It gets the path of each, \
     also on another device",
);

pub const INSTRUCTIONS: &str = "You're working in meh, in a git worktree made for this thread. \
Nobody is watching live, so carry on by yourself. Commit your work to its branch as you go, unless \
you're told not to. How it lands is up to the person and the project's instructions. If they don't \
say, don't push to the default branch: once it should land, open a pull request with `pr_open`. \
Only when a decision is genuinely the person's to make, ask with `ask_user`. To wait for anything, \
use `wait`.\n\n\
If they say to push to the default branch, rebase onto it and push from this worktree. The answer \
to `ask_user` comes as a message. `wait` is for checks, a review, other threads or some time: call \
it and end your turn, and never poll or sleep.\n\n\
Whenever you'll edit files or run more than one command, send `update_plan` with your first tool \
call. If the person asks for something unrelated to this thread, call `thread_offer` first and \
nothing else.";

pub const CHAT_INSTRUCTIONS: &str = "You're working in meh, in a chat: a thread that belongs to no \
project. It has a folder of its own, which starts empty. Nobody is watching live, so carry on by \
yourself. Put the files you make in that folder, and say which ones matter. Don't commit them or \
open a pull request: meh keeps them with the chat, and deletes them some time after it's archived. \
Only when a decision is genuinely the person's to make, ask with `ask_user`. To wait for anything, \
use `wait`.\n\n\
The answer to `ask_user` comes as a message. `wait` is for other threads or some time: call it and \
end your turn, and never poll or sleep.\n\n\
Whenever you'll edit files or run more than one command, send `update_plan` with your first tool \
call. In a chat the person can change the subject, so just go along with it: `thread_offer` isn't \
for chats.";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "update_plan",
        about: "Keep the plan the person sees. Send it with your first tool call whenever you'll \
                edit files or run more than one command, and as you go. Always alongside another \
                call, never by itself.",
        arguments: &[
            argument(
                "items",
                Kind::Steps,
                "The whole plan, in order: 1 to 12 steps of at most 7 words, with one in_progress. \
                 It replaces the last one, so send it again when the plan changes",
            ),
            argument(
                "scope",
                Kind::OneOf(&["first_task", "continuation", "new_task"]),
                "Always with items: what this request is to the thread. first_task: nothing is \
                 finished here yet. new_task: unrelated work, which builds on nothing done, found \
                 or decided here. Call thread_offer before you plan it. continuation: everything \
                 else, such as the next iteration, acting on what you found, or what a few tool \
                 calls settle. Also when you're unsure",
            ),
            argument(
                "advance",
                Kind::Flag,
                "Finish the step in progress and begin the next. Leave the last step in progress: \
                 it's finished when your turn ends",
            ),
            argument("done", Kind::Numbers, "Steps to finish, counting from 1"),
            argument("start", Kind::Number, "The step to begin, counting from 1"),
        ],
    },
    Tool {
        name: "thread_offer",
        about: "Ask if a new, unrelated task gets its own thread. Call it before anything else \
                when a request is a new_task, or they ask you to split one off. Returns at once: \
                then end your turn.",
        arguments: &[
            text("title", "The task in a few words, starting with a verb").required(),
            text(
                "prompt",
                "The task as they'd send it to a new thread: what they asked, the files or area \
                 if you know them, and what done looks like. It can't see this conversation",
            )
            .required(),
        ],
    },
    Tool {
        name: "thread_suggest",
        about: "Suggest work you noticed outside this task, such as a bug in passing or a \
                follow-up. They can start it from a card, and you carry on. Not for small or \
                doubtful things, or what they asked for.",
        arguments: &[
            text("title", "The work in a few words, starting with a verb").required(),
            text(
                "why",
                "One or two plain sentences: what you noticed, and what the thread would do",
            )
            .required(),
            text(
                "prompt",
                "Everything a new thread needs to know, with the files and what done looks like. \
                 It can't see this conversation",
            )
            .required(),
        ],
    },
    Tool {
        name: "thread_unsuggest",
        about: "Take back a suggestion that was done here after all or isn't needed anymore.",
        arguments: &[text("title", "The title you gave it").required()],
    },
    Tool {
        name: "thread_start",
        about: "Start another agent on a separate piece of work, in its own worktree branched from \
                your last commit. Commit first if it needs your changes.",
        arguments: &[
            text(
                "prompt",
                "Everything it needs to know. It can't see this conversation",
            )
            .required(),
            text("title", "A few words"),
            text(
                "profile",
                "An agent and account, by name. Defaults to yours. Check profile_list first",
            ),
            text(
                "model",
                "An ID from profile_list. Defaults to yours, or to the profile's own default if \
                 you name another profile",
            ),
            text(
                "effort",
                "One that profile_list has for the model. Defaults to yours, or to the model's \
                 own default if you name a model or another profile",
            ),
            text(
                "on",
                "A device, a tag such as gpu, or anywhere, which ignores CPU, memory and disk. \
                 Defaults to this device. Check device_list first. If the profile isn't signed in \
                 there, meh asks the person, and the thread starts once they have",
            ),
            FILES,
        ],
    },
    Tool {
        name: "device_list",
        about: "List devices that could run a subthread: tags, such as ios-simulator:ready from an \
                extension, turns running, and CPU, memory and disk left. Check before starting \
                subthreads, and avoid one that's low or full.",
        arguments: &[text("tag", "Only ones with this tag")],
    },
    Tool {
        name: "profile_list",
        about: "List profiles a subthread could use: each one's agent, the devices it's signed in \
                on, and its models and efforts. Check before starting a subthread with a profile, \
                model or effort other than yours.",
        arguments: &[],
    },
    Tool {
        name: "thread_send",
        about: "Send a message to a thread in this project.",
        arguments: &[THREAD, text("message", "What to say").required(), FILES],
    },
    Tool {
        name: "wait",
        about: "Wait for threads, your pull request's checks or review, or some time. Returns at \
                once: end your turn, and what happens comes as your next message. Never poll or \
                sleep.",
        arguments: &[
            argument(
                "for",
                Kind::OneOf(&["threads", "checks", "review", "time"]),
                "Defaults to threads. A new time replaces the one before",
            ),
            argument("threads", Kind::List, "All of these, by name"),
            text(
                "deadline",
                "How long at most, or for time, how long. Such as 30m or 2h. Default 1h, at most \
                 a day",
            ),
        ],
    },
    Tool {
        name: "thread_read",
        about: "Read a thread's state, latest messages and changed files. If it runs on another \
                device, its commits come here as a branch.",
        arguments: &[
            THREAD,
            argument("limit", Kind::Number, "How many messages. Default 3"),
            argument(
                "at",
                Kind::Number,
                "Read around this number from thread_search, not the latest",
            ),
        ],
    },
    Tool {
        name: "thread_search",
        about: "Find what was said and done before in this project's threads, archived ones too: \
                messages, answers, commands, files and pull requests. Newest first.",
        arguments: &[
            text(
                "words",
                "A few words. Each has to be there, or the start of a longer one",
            ),
            text(
                "file",
                "Only threads that changed a file with this in its path. Without words, all of those",
            ),
        ],
    },
    Tool {
        name: "thread_list",
        about: "List the threads you started, or every open thread in this project.",
        arguments: &[argument(
            "scope",
            Kind::OneOf(&["children", "project"]),
            "Defaults to children, the ones you started",
        )],
    },
    Tool {
        name: "thread_stop",
        about: "Interrupt a thread you started.",
        arguments: &[THREAD],
    },
    Tool {
        name: "ask_user",
        about: "Ask the person to decide something only they can. Returns at once: the answer \
                comes as a message, maybe hours later. Never ask for passwords or keys.",
        arguments: &[
            text(
                "question",
                "One short question, in a paragraph of its own. Then what they need to know to \
                 answer it, in Markdown",
            )
            .required(),
            argument("choices", Kind::List, "What they can choose from. Up to 9"),
            argument(
                "pick",
                Kind::Number,
                "The choice you'd make, counting from 1",
            ),
        ],
    },
    Tool {
        name: "reply",
        about: "Tell the person something mid-turn. Without a reply, your last message is your \
                answer. With one, it's hidden with your other text, so reply with the answer too.",
        arguments: &[text("message", "What they need to know, in Markdown").required()],
    },
    Tool {
        name: "notify",
        about: "Leave a one-line note in the conversation, without waiting for anything.",
        arguments: &[text("message", "One sentence").required()],
    },
    Tool {
        name: "show",
        about: "Show something in the conversation. Tables are CSV. Charts are \
                {\"type\": \"bar\" or \"line\", \"labels\": [...], \"series\": [{\"name\", \
                \"values\"}]}.",
        arguments: &[
            text("content", "What to show").required(),
            argument(
                "kind",
                Kind::OneOf(&["markdown", "table", "chart", "html"]),
                "Defaults to markdown. html is for what the others can't draw: a diagram, a mockup, \
                 something to try. One file with its CSS and scripts inline, since nothing loads \
                 from the web. It's about 700px wide and as tall as its content, so don't use vh. \
                 It already has the app's background, font and margin. For colours that follow the \
                 theme, use var(--text), --quiet, --line, --raise-2 (a box), --news, --needs-you, \
                 --failed, --open (good), and --series-1 to --series-8",
            ),
            text("title", "A few words"),
        ],
    },
    Tool {
        name: "preview",
        about: "Open a web page in a tab beside the conversation. Run your dev server on $PORT \
                first.",
        arguments: &[
            text("url", "A URL, or a port on this device").required(),
            text("title", "What the page is, in a few words. The tab's name"),
        ],
    },
    Tool {
        name: "extension_try",
        about: "Put a panel you write beside this thread, for when they want one or an extension \
                for meh. The first call makes a working one to change, and says how. Later ones say \
                what it drew, or what's wrong.",
        arguments: &[text(
            "folder",
            "Where it is or will be in this worktree, such as coverage. Its name comes from this: \
             lowercase letters, digits and hyphens",
        )
        .required()],
    },
    Tool {
        name: "pr_open",
        about: "Push your branch and open a pull request for it. That's how work lands, unless the \
                person or the project says otherwise. Use this instead of gh, so meh watches it at once.",
        arguments: &[
            text("title", "Title").required(),
            text("body", "Description, in Markdown").required(),
            argument(
                "ready",
                Kind::Flag,
                "Ready for review. Without this it's a draft",
            ),
        ],
    },
    Tool {
        name: "pr_status",
        about: "Read your pull request's checks, reviews and comments. Use this instead of gh, so \
                GitHub is asked only once for everybody.",
        arguments: &[],
    },
];

pub fn definitions() -> Value {
    TOOLS.iter().map(Tool::schema).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_short_description() {
        assert_eq!(TOOLS.len(), 21);
        for tool in TOOLS {
            assert!(tool.about.len() < 220, "{}", tool.name);
        }
    }

    #[test]
    fn what_matters_most_comes_before_codex_may_stop_reading() {
        const CODEX_COUNTS_ON: usize = 512;
        let (first, _) = INSTRUCTIONS.split_once("\n\n").unwrap();
        assert!(first.len() <= CODEX_COUNTS_ON, "{}", first.len());
        for tool in ["pr_open", "ask_user", "wait"] {
            assert!(first.contains(&format!("`{tool}`")), "{tool}");
        }
    }

    #[test]
    fn a_tool_looks_the_way_mcp_wants() {
        let all = definitions();
        let named = |name: &str| {
            let mut all = all.as_array().unwrap().iter();
            all.find(|tool| tool["name"] == name).unwrap()
        };
        let ask = named("ask_user");
        assert_eq!(ask["inputSchema"]["required"], json!(["question"]));
        let choices = &ask["inputSchema"]["properties"]["choices"];
        assert_eq!(choices["type"], "array");
        assert_eq!(choices["items"], json!({"type": "string"}));
        let wait = &named("wait")["inputSchema"]["properties"];
        assert_eq!(wait["for"]["enum"][1], "checks");
    }
}
