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
    pub before: &'static [Before],
    pub loading: ToolLoading,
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

fn only_html(mut arguments: Value) -> Result<Value, &'static str> {
    if arguments["kind"] != "html" {
        return Err(
            "this shows only HTML now. Put Markdown and tables in your answer, and draw a chart \
             as HTML",
        );
    }
    let html = arguments["content"].take();
    Ok(json!({"html": html, "title": arguments["title"]}))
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
            Kind::Object => "object",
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
    fn schema(&self, meta: impl Fn(ToolLoading) -> Option<Map<String, Value>>) -> Value {
        let all = self.arguments.iter();
        let properties: Map<_, _> = all.map(|one| (one.name.to_owned(), one.schema())).collect();
        let required: Vec<_> = self.arguments.iter().filter(|one| one.required).collect();
        let required: Vec<_> = required.iter().map(|one| one.name).collect();
        let schema = json!({"type": "object", "properties": properties, "required": required});
        let mut tool = json!({"name": self.name, "description": self.about, "inputSchema": schema});
        if let Some(extra) = meta(self.loading).filter(|extra| !extra.is_empty()) {
            tool["_meta"] = Value::Object(extra);
        }
        tool
    }
}

const THREAD: Argument = text(
    "thread",
    "Its name, its link, the start of its ID, or its pull request, such as #482",
)
.required();

const ITS_PROJECT: Argument = text(
    "project",
    "The project it's in, by name or repository from project_list, if not yours. A link or a whole \
     ID doesn't need it",
);

const IN_PROJECT: Argument = text(
    "project",
    "Look in this project instead of yours, by name or repository from project_list",
);

const FILES: Argument = argument(
    "files",
    Kind::List,
    "Paths of files it needs that aren't in git, such as build output. It gets the path of each, \
     also on another device",
);

const PAGE_FILE: Argument = text(
    "file",
    "Its path, instead of html, so you write it only once",
);

const START_IN: Argument = text(
    "project",
    "Start it in this project instead of yours, by name or repository from project_list. It starts \
     from that project's default branch, and its commits stay there. You hear its result",
);

const FOR_PROJECT: Argument = text(
    "project",
    "The project the subthread is for, if not yours, by name or repository from project_list",
);

const OTHER_PROJECT: Argument = text(
    "project",
    "The project it belongs in, by name or repository, if that isn't yours. Check project_list \
     first. A thread in another project starts from its default branch",
);

pub const INSTRUCTIONS: &str = "You're working in meh, in a git worktree made for this thread. \
Nobody is watching live, so carry on by yourself. Commit your work to its branch as you go, unless \
you're told not to. How it lands is up to the person and the project's instructions. If they don't \
say, don't push to the default branch: once it should land, open a pull request with `pr_open`. \
Only when a decision is genuinely the person's to make, ask with `user_ask`. To wait for CI, \
reviews or time, use `wait`.\n\n\
If they say to push to the default branch, rebase onto it and push from this worktree. The answer \
to `user_ask` comes as a message. Subthreads you start wake you automatically when they finish, \
fail, or ask something you can answer; end your turn when you have nothing left to do. `wait` is \
for checks, GitHub runs, a review, unrelated threads or some time: call it and end your turn, and \
never poll or sleep.\n\n\
Whenever you'll edit files or run more than one command, send `plan_update` with your first tool \
call. If the person asks for something unrelated to this thread, call `thread_suggest` with \
`ask: true` first and nothing else. Also if it belongs in another project: find that with \
`project_list`, not by looking for its files on this computer. When they ask for an extension or a \
connector, they usually mean one of meh's, not code or a file in the project: start with \
`settings_read`. So does anything else in meh itself.";

pub const CHAT_INSTRUCTIONS: &str = "You're working in meh, in a chat: a thread that belongs to no \
project. It has a folder of its own, which starts empty. Nobody is watching live, so carry on by \
yourself. Put the files you make in that folder, and say which ones matter. Don't commit them or \
open a pull request: meh keeps them with the chat, and deletes them some time after it's archived. \
Only when a decision is genuinely the person's to make, ask with `user_ask`. To wait for time or \
unrelated threads, use `wait`.\n\n\
The answer to `user_ask` comes as a message. Subthreads you start wake you automatically when \
they finish, fail, or ask something you can answer; end your turn when you have nothing left to \
do. `wait` is for unrelated threads or some time: call it and end your turn, and never poll or \
sleep.\n\n\
Whenever you'll edit files or run more than one command, send `plan_update` with your first tool \
call. In a chat the person can change the subject, so just go along with it. `thread_suggest` with \
`ask: true` is only for work that belongs in one of their projects, which `project_list` has. When \
they ask for an extension or a connector, they usually mean one of meh's, not code or a file: \
start with `settings_read`. So does anything else in meh itself.";

const LONGEST_ABOUT: usize = 219;

const _: () = {
    let mut at = 0;
    while at < TOOLS.len() {
        assert!(TOOLS[at].about.len() <= LONGEST_ABOUT, "{}", TOOLS[at].name);
        at += 1;
    }
};

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "plan_update",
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
                 or decided here. Call thread_suggest with ask: true before you plan it. \
                 continuation: everything else, such as the next iteration, acting on what you \
                 found, or what a few tool calls settle. Also when you're unsure",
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
        before: &[renamed("update_plan")],
        loading: ToolLoading::Eager,
    },
    Tool {
        name: "thread_suggest",
        about: "Suggest another thread, as a subthread of this one or top-level. They can start \
                it from a card while you carry on, or set ask to let them pick before doing an \
                unrelated request.",
        arguments: &[
            text("title", "The work in a few words, starting with a verb").required(),
            text(
                "prompt",
                "Everything the new thread needs to know, with the files and what done looks \
                 like. It can't see this conversation",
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
                "One or two plain sentences: what you noticed, and what the thread would do. \
                 Required unless ask is true",
            ),
            argument(
                "ask",
                Kind::Flag,
                "Set true only before anything else when the person just asked for a new_task or \
                 work in another project, or asked to split one off. Returns at once: then end \
                 your turn",
            ),
            OTHER_PROJECT,
        ],
        before: &[Before {
            name: "thread_offer",
            now: offer_as_suggest,
        }],
        loading: ToolLoading::Eager,
    },
    Tool {
        name: "thread_unsuggest",
        about: "Take back a suggestion that was done here after all or isn't needed anymore.",
        arguments: &[text("title", "The title you gave it").required()],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "thread_start",
        about: "Start another agent on a separate piece of work, in its own worktree branched from \
                your last commit. Commit first if it needs your changes. You'll hear automatically \
                when it finishes, fails, or needs an answer.",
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
            START_IN,
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "project_list",
        about: "List the person's projects and their repositories. Check it when work seems to \
                belong somewhere else, or to start, find, read or message a thread there.",
        arguments: &[],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "device_list",
        about: "List devices that could run a subthread, as JSON: load, hardware, and tags, such as \
                gpu if threads can run CUDA or ROCm. null is unknown, and [] is none. Check before \
                starting one, and avoid any that's low.",
        arguments: &[text("tag", "Only ones with this tag"), FOR_PROJECT],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "profile_list",
        about: "List profiles a subthread could use: each one's agent, devices, what's left of its \
                limits, models and efforts. Check before starting a subthread with a profile, model \
                or effort other than yours. Avoid one that's out.",
        arguments: &[FOR_PROJECT],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "thread_send",
        about: "Send a message to a thread, also one in another project.",
        arguments: &[
            THREAD,
            text("message", "What to say").required(),
            FILES,
            ITS_PROJECT,
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "wait",
        about: "Wait for checks, a review, a GitHub run, some time, or an unrelated thread. Your \
                own subthreads wake you automatically. Returns at once: end your turn, and never \
                poll or sleep.",
        arguments: &[
            argument(
                "on",
                Kind::List,
                "checks, review, a link to a GitHub run, commit or pull request, or an unrelated \
                 thread's name or link (your own subthreads wake you automatically). checks are \
                 your pull request's, or else your last push's. Leave it out to wait for some time",
            ),
            text(
                "why",
                "What you expect by then, in a few words, such as Apple to notarize the app",
            ),
            text(
                "deadline",
                "How long at most, such as 30m or 2h. Default 1h, at most a day. A new wait for \
                 some time replaces the one before",
            ),
        ],
        before: &[],
        loading: ToolLoading::Eager,
    },
    Tool {
        name: "thread_read",
        about: "Read a thread's state, latest messages and changed files, also of one in another \
                project. If one of yours runs on another device, its commits come here as a branch.",
        arguments: &[
            THREAD,
            argument("limit", Kind::Number, "How many messages. Default 3"),
            argument(
                "at",
                Kind::Number,
                "Read around this number from thread_search, not the latest",
            ),
            ITS_PROJECT,
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "thread_search",
        about: "Find what was said and done before in a project's threads, archived ones too: \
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
            IN_PROJECT,
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "thread_list",
        about: "List your subthreads, or every open thread in a project.",
        arguments: &[
            argument(
                "scope",
                Kind::OneOf(&["children", "project"]),
                "Defaults to children, your subthreads. With another project, it's always \
                 all of them",
            ),
            IN_PROJECT,
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "thread_adopt",
        about: "Take over an open thread and those below it, as if you had started it: its \
                results and questions come to you. Only when the person asks you to coordinate \
                that thread. To write to one, use thread_send.",
        arguments: &[THREAD, ITS_PROJECT],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "thread_stop",
        about: "Stop one of your subthreads, and all it left running.",
        arguments: &[THREAD],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "thread_answer",
        about: "Answer a question of a thread directly below yours, in place of the person. Only if you \
                know the answer from your task or conversation. Otherwise leave it for them: they \
                were asked too.",
        arguments: &[
            THREAD,
            text("question", "The question's ID, from its news or thread_read").required(),
            text("answer", "One of its choices, or your own words").required(),
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "thread_update",
        about: "Rename your thread or one below it, or archive one below it that's done and \
                whose work you've taken in. Archive from the bottom up, one at a time.",
        arguments: &[
            text(
                "thread",
                "Its name, or the start of its ID. Yours if you leave it out",
            ),
            text("title", "A new title, of a few words. Not together with archive"),
            argument(
                "archive",
                Kind::Flag,
                "Archive it. Its worktree goes an hour later. Its commits and conversation stay",
            ),
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "user_ask",
        about: "Ask the person to decide something only they can. They see it once your turn \
                ends, and the answer comes as a message. For a password or key, use user_secret.",
        arguments: &[
            text(
                "question",
                "One short question, in a paragraph of its own. Then what they need to know to \
                 answer it, in Markdown. They may read only this, so don't refer to your other \
                 text",
            )
            .required(),
            argument("choices", Kind::List, "What they can choose from. Up to 9"),
            argument(
                "pick",
                Kind::Number,
                "The choice you'd make, counting from 1",
            ),
        ],
        before: &[renamed("ask_user")],
        loading: ToolLoading::Eager,
    },
    Tool {
        name: "user_secret",
        about: "Ask the person for one password or key. They see it once your turn ends, and a \
                message says which file it's in. Never print it: what a command prints is kept.",
        arguments: &[
            text(
                "name",
                "What it's called, such as STRIPE_API_KEY: letters, digits and _",
            )
            .required(),
            text(
                "why",
                "What you need it for, and where they find it. One or two sentences",
            )
            .required(),
            argument(
                "minutes",
                Kind::Number,
                "How long you need it. Defaults to 60, and 1440 at most. Then meh deletes it",
            ),
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "user_reply",
        about: "Send the person something mid-turn that they should see word for word, such as a \
                draft or a snippet, while you carry on. Not for progress or your final answer: \
                write those as usual. To ask something, use user_ask.",
        arguments: &[text("message", "What they should see, in Markdown").required()],
        before: &[renamed("reply")],
        loading: ToolLoading::Eager,
    },
    Tool {
        name: "user_notify",
        about: "Leave a one-line note in the conversation, without waiting for anything.",
        arguments: &[text("message", "One sentence").required()],
        before: &[renamed("notify")],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "stay_quiet",
        about: "Keep a wake-up turn quiet when there's nothing for the person. Call it and end \
                your turn: they won't be notified and the turn stays folded away.",
        arguments: &[],
        before: &[],
        loading: ToolLoading::Eager,
    },
    Tool {
        name: "goal_update",
        about: "Say that a goal the person set is met, or that you're stuck on it. Only for a goal \
                that meh told you of by name: never make one up. While it's open, meh starts another \
                turn each time yours ends.",
        arguments: &[
            text("goal", "The name meh gave it").required(),
            argument(
                "status",
                Kind::OneOf(&["met", "blocked", "dropped"]),
                "met only once you checked that all of it is true. blocked when only the person can \
                 get you further. dropped only when they said to give it up",
            )
            .required(),
            text(
                "note",
                "In a sentence or two, for the person: what proves it, what you need, or why it's \
                 dropped",
            )
            .required(),
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "html_check",
        about: "See a page you wrote before html_show shows it: a picture at its real width and in \
                the app's look, its height, and what went wrong. Only you see it. Never use a \
                server or a browser for that.",
        arguments: &[
            text("html", "The page, written the way html_show says"),
            PAGE_FILE,
            argument("width", Kind::Number, "Defaults to 700. A phone has 360"),
            argument(
                "theme",
                Kind::OneOf(&["dark", "light"]),
                "Defaults to dark. They may use either",
            ),
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "html_show",
        about: "Show a page you wrote in the conversation: a diagram, a chart, a mockup, something \
                to try. Use html_check first. Markdown and tables go in your answer.",
        arguments: &[
            text(
                "html",
                "One file with its CSS and scripts inline, since nothing loads from the web. A \
                 frame needs srcdoc. It's about 700px wide and as tall as its content, so don't use vh. It already has the \
                 app's background, font and margin. For colours that follow the theme, use \
                 var(--text), --quiet, --line, --raise-2 (a box), --news, --needs-you, --failed, \
                 --open (good), and --series-1 to --series-8. Those suit a diagram or a chart. A page \
                 that's a design of its own, such as a mockup, a game or another product's look, \
                 should have its own colours, type and background",
            ),
            PAGE_FILE,
            text("title", "A few words"),
        ],
        before: &[Before {
            name: "show",
            now: only_html,
        }],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "file_show",
        about: "Show files in the conversation: reports, images, 3D models, tables or data. One \
                call is one delivery, and links in Markdown open sibling files shown with it. A \
                path in text isn't a delivery.",
        arguments: &[
            argument(
                "files",
                Kind::List,
                "Paths of files to show (Markdown, images, .glb, CSV, JSON, code, audio, or any file). \
                 Relative links inside a Markdown file open sibling files included in the same call",
            )
            .required(),
            text(
                "title",
                "A short label for what you're showing, such as Critic report",
            ),
        ],
        before: &[renamed("image_show")],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "page_open",
        about: "Open a website for the person, in a tab beside the conversation. Run your dev \
                server on $PORT first.",
        arguments: &[
            text("url", "A URL, or a port on this device").required(),
            text("title", "What the page is, in a few words. The tab's name"),
        ],
        before: &[renamed("preview")],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "panel_list",
        about: "List the panels beside the conversation, such as the terminal, live screens and what \
                extensions show",
        arguments: &[],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "panel_read",
        about: "See a panel beside the conversation as the person does. Use it when they say this or \
                here and you can't tell what they mean.",
        arguments: &[text("panel", "Its name, from panel_list").required()],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "settings_read",
        about: "Start here when they ask for an extension or a connector, also with a GitHub \
                repository. Says what meh itself has and what you can change in it. Never clone \
                or copy one yourself. Call it before settings_change.",
        arguments: &[
            text("about", "What you want to see or change, such as extensions").required(),
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "settings_change",
        about: "Change something in meh itself, such as installing an extension. The person has \
                to allow it with a button in this thread: a yes in a message doesn't count. Once \
                they've been asked, end your turn. You'll hear the answer.",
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
    },
    Tool {
        name: "extension_try",
        about: "Write a new panel for meh, beside this thread. To install an extension that \
                exists, use settings_read. The first call makes a sample to change, and says how. \
                Later ones say what it drew, or what's wrong.",
        arguments: &[text(
            "folder",
            "Where it is or will be in this worktree, such as coverage. Its name comes from this: \
             lowercase letters, digits and hyphens",
        )
        .required()],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "skill_load",
        about: "Get a skill before you follow it. Call it when a skill says so, or when a skill, a \
                connector or the person names one you don't have. You get its instructions, and a \
                folder with all its files.",
        arguments: &[text(
            "skill",
            "Its whole name, such as sentry:debug-issue, or its connector and address, such as \
             sentry:skill://debug-issue/SKILL.md",
        )
        .required()],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "skill_list",
        about: "Find skills from connectors and repositories, also those turned on since you \
                started. Get one with skill_load.",
        arguments: &[
            text("search", "Words in its name or what it's for"),
            text("cursor", "From the answer before"),
        ],
        before: &[],
        loading: ToolLoading::Default,
    },
    Tool {
        name: "pr_open",
        about: "Push this thread's own branch and open its pull request, or add to the open one. \
                That's how work lands, unless the person or the project says otherwise. Uses the \
                person's sign-in, and meh watches it.",
        arguments: &[
            text("title", "Title").required(),
            text("body", "Description, in Markdown").required(),
            argument(
                "ready",
                Kind::Flag,
                "Ready for review. Without this it's a draft",
            ),
        ],
        before: &[],
        loading: ToolLoading::Eager,
    },
    Tool {
        name: "pr_status",
        about: "Read your own pull request's checks, reviews and comments, as meh has them for \
                everybody. For all else on GitHub, use gh if you have it.",
        arguments: &[argument(
            "number",
            Kind::Number,
            "Which of yours, if you have several. Defaults to the one from the branch you're on",
        )],
        before: &[],
        loading: ToolLoading::Default,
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

pub fn as_now(name: &str, arguments: Value) -> Result<(&str, Value), &'static str> {
    let before = |tool: &'static Tool| {
        let mut all = tool.before.iter();
        all.find(|before| before.name == name)
            .map(|before| (tool.name, before.now))
    };
    match TOOLS.iter().find_map(before) {
        Some((name, now)) => Ok((name, now(arguments)?)),
        None if name == "wait" => Ok((name, waits_as_now(arguments))),
        None => Ok((name, arguments)),
    }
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
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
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
        let asks = json!({"question": "Which?"});
        assert_eq!(as_now("ask_user", asks.clone()), Ok(("user_ask", asks)));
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
    fn what_was_shown_before_is_a_page_or_says_where_it_goes_now() {
        let page = json!({"kind": "html", "title": "Two", "content": "<p>Hi"});
        let now = json!({"html": "<p>Hi", "title": "Two"});
        assert_eq!(as_now("show", page), Ok(("html_show", now)));
        for other in [json!({"content": "# Hi"}), json!({"kind": "table"})] {
            assert!(as_now("show", other).unwrap_err().contains("your answer"));
        }
    }

    #[test]
    fn what_matters_most_comes_before_codex_may_stop_reading() {
        const CODEX_COUNTS_ON: usize = 512;
        let (first, _) = INSTRUCTIONS.split_once("\n\n").unwrap();
        assert!(first.len() <= CODEX_COUNTS_ON, "{}", first.len());
        for tool in ["pr_open", "user_ask", "wait"] {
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
        let ask = named("user_ask");
        assert_eq!(ask["inputSchema"]["required"], json!(["question"]));
        let choices = &ask["inputSchema"]["properties"]["choices"];
        assert_eq!(choices["type"], "array");
        assert_eq!(choices["items"], json!({"type": "string"}));
        let wait = &named("wait")["inputSchema"]["properties"];
        assert_eq!(wait["on"]["type"], "array");
        assert_eq!(wait.as_object().unwrap().len(), 3);
        assert!(
            all.as_array()
                .unwrap()
                .iter()
                .all(|tool| tool.get("_meta").is_none())
        );
    }

    #[test]
    fn eager_tool_metadata_is_only_applied_where_the_harness_wants_it() {
        let claude = crate::harness::on_device(meh_proto::profile::Harness::ClaudeCode);
        let listed = definitions_for(&*claude);
        let eager: BTreeSet<_> = listed
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| {
                let meta = tool.get("_meta")?;
                assert_eq!(meta, &json!({"anthropic/alwaysLoad": true}));
                tool["name"].as_str()
            })
            .collect();
        let expected: BTreeSet<_> = [
            "plan_update",
            "thread_suggest",
            "wait",
            "user_ask",
            "user_reply",
            "stay_quiet",
            "pr_open",
        ]
        .into_iter()
        .collect();
        assert_eq!(eager, expected);

        for harness in [
            meh_proto::profile::Harness::Codex,
            meh_proto::profile::Harness::Antigravity,
        ] {
            let device = crate::harness::on_device(harness);
            let listed = definitions_for(&*device);
            assert!(
                listed
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|tool| tool.get("_meta").is_none()),
                "{harness:?}"
            );
        }
    }
}
