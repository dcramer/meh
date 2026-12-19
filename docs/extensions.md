# Extensions

From 17 December 2026. [What's built](#whats-built) is the engine, Changes and Files on it, the settings page, and
making your own in a thread. The rest is a proposal. It replaces "Plugins" in [design.md](design.md#plugins), and what
people are told is on [the extensions page](../web/site/src/content/docs/docs/extensions.mdx). Numbers are
[measured](#what-was-measured), and what's still a guess is under [Try first](#try-first).

## The short answer

- **An extension extends the app:** its panel, its menus and its search. It never changes how an agent runs.
- **Its hooks are the few our own panels need,** such as "the files changed", and [they only watch](#hooks). Changing
  something takes a click.
- **What agents can do comes from MCP servers.** You add your own under Connectors, and meh's MCP proxy gives them to
  every agent. An extension [can bring one](#tools-for-agents), such as [a browser](#live-screens) that you can watch,
  and it's there for as long as the extension is on. **Next:** [an iPhone's simulator](#the-ios-simulator).
- **It's a folder** in the open [Agent Plugins](https://agent-plugins.org/specification) format, with our part in
  `tools.meh/`.
- **Its code is TypeScript, not Rust, and it runs inside WebAssembly,** in the desktop app. No build step, and a save
  shows up in milliseconds. It can reach only what the app hands it.
- **It draws with meh's own parts.** It returns a `View`, as our panels do today.
- **People write their own, or add one from Git.** There's no catalog and nobody reviews them, so the wall and what a
  person agreed to are all there is.
- **It asks for [scopes](#scopes),** such as GitHub, and a person agrees to them before it's installed. Nobody pastes a
  key, and an extension never gets one.
- **The gateway owns everything shared:** what's installed, what each may do, the sign-ins and the requests.
- **Settings > Extensions lists them,** ours and yours.

**For whoever writes one, [the spec](../web/site/src/content/docs/docs/extension-spec.mdx) says every field, call and limit.**
This page says why. What an extension can do changes there first, and a test runs the example in it.

## What's built

| | Where |
| --- | --- |
| **The engine:** QuickJS in `engine.wasm`, the wall around it, and the `meh` module | `crates/meh-extensions`. `meh.d.ts` is the whole API. `scripts/engine.sh` builds `engine.wasm` again after a change to `engine/` |
| **Changes and Files,** in TypeScript | `crates/meh-extensions/extensions`. mehd no longer has them |
| **Looking into a thread's folder,** and hearing when what was seen is different | `Look` and `Watched` in `meh-proto`, answered by `mehd/src/desk/folder.rs` |
| **Drawing them,** beside mehd's own panels | `meh-app/src/panel/extensions.rs` |
| **On and off,** shared by every device | `Op::Extension { id, on }`, and Settings > Extensions |
| **Trying one in a thread:** the `extension_try` tool, `EventKind::Trying`, and what the app says back | `mehd/src/desk/trying.rs`, `meh-app/src/panel/trial.rs`. A new one starts as `crates/meh-extensions/starter` |
| **Keeping one,** for every app | `Op::ExtensionKept`, with all its files in the shared settings: 64 KB at most, signed, and never from an agent |
| **Tools for agents:** a server that an extension brings, in `mcp.json` | `Program` in `meh-proto/src/extension/program.rs` reads the command. `connectors::extensions` adds it to a thread's servers, and `mehd/src/desk/extensions.rs` unpacks its files and clears them away. `mehd/src/desk/trying.rs` does it for one you're trying, after `ThreadCommand::LetRun` |
| **A live screen,** from the server to the panel | `mehd/src/screens.rs` listens to the server, and apps ask with `ForThread::SeeScreens`, `SeeScreen` and `UseScreen`. `meh-app/src/screen.rs` draws it |
| **Asking GitHub:** `thread.ask`, checked against what was agreed to | `mehd/src/gateway/outside.rs`, over `POST /v1/threads/{thread}/ask`. `May` and the hash are in `meh-proto/src/extension.rs` |
| **Signing in to GitHub from the panel** | `no_github` in `meh-client/src/connectors.rs` |
| **A choice for a project,** after a click | `Op::ProjectChoice` |
| **Starting a thread and keeping a note on one,** after a click | `StartThread.notes`, `ThreadCommand::Note` and `EventKind::Noted` |
| **Markdown, and rows you can search** | `View::Markdown` and `find` on `View::Rows` |
| **Four examples:** Coverage, Leftovers, Issues and Browser | `crates/meh-extensions/examples`, each a package of its own, tested in the engine. meh offers the last two in Settings > Extensions: `offered` in `src/lib.rs`. [What they taught us](#the-examples) |
| **`View` that survives a kind it doesn't know** | It says "Update meh to see this." |

App and mehd both have to be new enough. An older app finds no Changes or Files on a newer mehd, and a newer app says that
an older device needs an update first.

## The options

### Where it runs

| | For | Against |
| --- | --- | --- |
| **In the desktop app** (this) | It can add to anything the app draws. The app knows every thread already, and a click is answered at once | Only while an app is open, and in each one that is. A file comes over the link |
| **In mehd, on the thread's worker,** as in our first design | Next to the files, once, with every app closed | It can add a panel and nothing else, since the rest of the app isn't there |
| **On the gateway** | Once, for every thread, always | It has no screen and no files. Extensions for it may come one day, and aren't part of this |

### What runs it

| | Wall | Start | Memory each | Adds to the app | To write one |
| --- | --- | --- | --- | --- | --- |
| **TypeScript in WebAssembly** (this) | Yes | 0.2 ms | 0.6 MB | 7.5 MB | A `.ts` file |
| **Rust to WebAssembly,** as in Zed and our first design | Yes | Not measured | Not measured | 11 to 14 MB more than the runtime alone, since it needs a compiler | A Rust toolchain, and a build before each try |
| **TypeScript right in the app,** in QuickJS | Only QuickJS itself, which is C. A bug in it is a bug in the app, next to your keys | 0.1 ms | 0.2 MB | 4.5 MB | A `.ts` file |
| **A Node process,** as in Pi, Raycast and Orca's workers | None. It's your user | 10 ms | 41 MB | Node, which the app doesn't have | A `.ts` file and all of npm |

Both of what we wanted from WebAssembly, fast and safe, survive having JavaScript inside it. What we give up is speed in
heavy work: QuickJS interprets, so an extension shouldn't parse 50 MB. If one has to, a compiler is the later step, and
it's the same wall.

One `engine.wasm` holds QuickJS. It's compiled once, when meh is built, so the app loads it ready and has no compiler in
it. An extension is only text.

### How it draws

| | For | Against |
| --- | --- | --- |
| **`View`, drawn by the app** (this) | Looks like meh, works by keyboard, and can't pretend to be a page | Only what `View` has |
| **HTML in a locked frame** (later, for what `View` can't do) | Anything. The frame exists | A browser view each, looks foreign, and waits for the Mac fix |
| **Its own drawing code** | The most freedom | It would need the app's own drawing library, and break when that changes. No |

Raycast draws natively from a tree for the same reason. Orca offers both.

### What's in the box

**Agent Plugins 1.1,** published by Amazon, Cursor, Google, Microsoft, OpenAI and Vercel. It has fixed places for skills,
MCP servers and hooks, and each client gets a folder under a domain it owns. It says nothing about installing, permissions
or a sandbox, so those are ours.

meh reads `plugin.json`, `tools.meh/` and [`mcp.json`](#tools-for-agents). Skills and hooks stay
with the agents. What using the format gets us is that one repository can hold an extension for meh and a plugin for
Cursor or Codex, and room to read more of it later.

### Where they come from

| | For | Against |
| --- | --- | --- |
| **A Git address, or a thread that wrote one** (this) | Nothing to run or review. A private repository works like any other | Nobody has read it. People hear of one the way they hear of any repository |
| **A list we review** | Somebody has read it | That's a job, for every version of every one. We won't |
| **A service with accounts** | One place to look | Uploads, moderation and stolen accounts. Open VSX was hit through [what looked like a publisher's stolen access](https://socket.dev/blog/glassworm-loader-hits-open-vsx-via-suspected-developer-account-compromise) |

## How it works

This is the whole of it, built or not.

### The folder

```
coverage/
├── plugin.json
└── tools.meh/
    └── main.ts
```

```json
{
  "$schema": "https://agent-plugins.org/schemas/1.1.0/plugin.schema.json",
  "name": "coverage",
  "description": "What this thread's tests cover",
  "extensions": {
    "tools.meh": {
      "api": 1,
      "panel": { "name": "Coverage", "icon": "gauge" },
      "commands": { "test": { "name": "Test what isn't covered", "in": ["search", "thread"] } },
      "may": { "read": ["coverage/**"], "say": true }
    }
  }
}
```

```ts
import { extension, ui, type Thread } from "meh";

export default extension({
  panel: async (thread) =>
    ui.rows((await files(thread)).map((file) => ({ title: file.path, mono: true, detail: `${file.percent}%` }))),
  commands: {
    test: async (thread) => {
      const bare = (await files(thread)).filter((file) => file.percent < 50).map((file) => file.path);
      await thread.send(`Write tests for ${bare.join(", ")}.`);
    },
  },
});

const files = async (thread: Thread) => JSON.parse(await thread.read("coverage/summary.json")).files;
```

An extension from Git is named after its repository, `acme/coverage`, so nobody can use a name that isn't theirs. One
that was kept from a thread is `own:coverage`, so it never takes the place of one of ours.

### What it can add

| | Where | When |
| --- | --- | --- |
| **A panel** and its line on the overview | The panel | Here |
| **A command** | Search, a thread's menu, or both | Next |
| **Text in the composer,** for you to read and send | The composer, from a command | Next |
| **Settings** of its own | Its page in settings | Next |
| **A mark on a thread** | Its row in the sidebar: one icon, with a tip. No text and no count | With the first that needs it |
| **A shortcut** | You choose it, on its page. It can't bring one | With the first that needs it |
| **A page** in HTML | The locked frame | After [#11](https://github.com/dcramer/meh/issues/11) |

Themes and editors aren't here. Nobody has asked, and each is a promise to keep.

### Hooks

**A hook goes in when something real needs it, and not before.** So these come from the panels we have. mehd's own are
redrawn 2 seconds after the thread's log grows, which is a guess, and sometimes a wrong one.

| Hook | Who needs it | |
| --- | --- | --- |
| **Files changed,** or the folder went away | Changes, Files, and any coverage panel | Here |
| **Open this** | Files for a file somebody clicked, Changes for a change | Here |
| **The thread changed:** its name or its pull request | Changes, which offers to open one | Here |
| **Tokens changed,** also a subthread's | Usage, if it moves | The app hears it |
| **What runs in the background changed** | Terminal, for its line on the overview | The app hears it |
| **The dev server started or stopped,** or an agent showed a page | Dev server | mehd tries the port each time it's asked. Nothing says so when it opens |

**None needs a handler.** An extension hears about what it read: one that called `thread.changes()` is drawn again when
the files change. Nobody has to list events, or forget one.

mehd looks again at what was read, every second, or less often when looking takes long: it rests 20 times as long as it
looked, and longer the more it watches. It compares, and says so when something is different. So an edit from a terminal
or an editor shows too, and nothing has to watch a whole folder. Only the thread that's open is looked at.

**A closed panel asks for nothing,** and asks again when it's opened. "2 files" beside the button that opens it is counted
when you open the thread and each time its agent stops working, not all the while. So it can be behind during a turn, or
after an edit of your own. Only one you're trying is still looked at, since the agent waits for that.

"Open this" is a line in the manifest, `"opens": "file"`. The panel is then drawn with `{ file: "src/a.ts" }`.
A link in a message can also have a line, start with `./`, or be a full path, also one from Windows. The app asks the
worker where it leads, as `Look::Find`, since only that knows the folder. So an extension always gets a path from the
folder, and the `line` by itself. With a `mehd` that doesn't know the question, it gets the link as it was written.

If two extensions open files, you choose which one does. With only ours there's nothing to choose.

**All of them only watch.** They're told afterwards, nothing waits for them, and none can send, start, stop or archive.
What changes something takes a click. So nothing starts twice when two apps are open, and hooks can't set each other off.

Left out, since we know of no use:

| | Instead |
| --- | --- |
| A thread started, finished, failed or needs you | meh marks it and notifies already. If somebody wants that in Slack, this is the likeliest next one |
| Stepping in before a message is sent | Nothing |
| Refusing a tool call, changing its result, or keeping an agent going, as the agents' own hooks can | It would have to hold on every device and with every app closed. If it ever comes, it's for the gateway |

People's own hooks still run: Claude Code reads its user, project and local settings in meh too, for the sign-in it also
has outside meh.

### The examples

Each uses only what's here, and is something we'd want beside a thread.

| | Shows | Uses |
| --- | --- | --- |
| **Coverage** | How much of what the thread changed is tested, from `lcov.info` or `coverage-summary.json`. It asks the agent to test the rest | `read`, `changes`, `say` |
| **Leftovers** | To-dos, debugging, skipped tests and conflicts in lines the thread added. It asks the agent to clean them up | `changes`, `say` |
| **Issues** | The project's open GitHub issues, yours first, and one in full. A click starts a thread with it, or sends it to this one. A thread that came from an issue shows that one | `ask`, `say`, and a note |

Issues was the test of whether a service can be one small package. It is: nothing in meh knows what an issue is.

The first two were run on 40 commits of this repository and on a real report, which made-up data hadn't prepared them for:

- **One look for each changed file** is a lot when 300 changed. So everything that's watched shares one limit now: mehd
  spends at most a twentieth of its time looking, however much is watched.
- **At most 256 looks at once.** Leftovers stops at 200 files and says so.
- **"Not measured" isn't "covered".** An extension has to say which it is, and ours didn't at first.

### Scopes

**A scope is one thing an extension may do,** such as reading from GitHub. An extension lists what it wants in `may`.
Agreeing to that is what installs it, and it gets nothing else.

```json
"may": {
  "changes": true,
  "read": ["coverage/"],
  "ask": ["api.github.com"],
  "say": true
}
```

| Scope | People read | It gets | Who checks | |
| --- | --- | --- | --- | --- |
| `changes` | See what a thread changed | The changed files and their diffs | The app | Here |
| `read` | Read some files in a thread's worktree, with their places below. For `true`: read any file there | Those files, never through a link that leaves the folder | The app | Here |
| `ask` | Read what you can see on GitHub | Requests to it with your sign-in, if they only read. GitHub is the only one so far | The gateway | Here |
| `say` | Send messages and start threads | A message, and a new thread, right after the click | The app | Here |
| `threads` | See your threads | Their names, state, tokens and pull requests | The app | With the first board |
| `change_pull_request` | Comment on, approve and merge pull requests | The same, done by the gateway. meh asks before each, in its own words | The gateway | If Pull request moves |

**A service is one scope: which extension gets your sign-in for which address.** The gateway holds the sign-ins, so it's
the only way there, and it adds yours only for the extensions that were agreed to. Inside one, an extension asks for
what it needs. Finer scopes, such as issues but not code, would be more to read before agreeing, and to keep up with.

**What it knows about the thread needs no scope.** A panel is told the thread's title, project, repository, branch, pull
request and what it kept there, and uses them however it likes. People put an issue's number in a branch, for one.

**meh writes the words,** from this list, so an author can't make one sound milder. A scope that this meh doesn't know
stops the extension from loading, so nobody agrees to half of what it wants.

**All or nothing.** A switch for each scope would mostly make panels that half work.

#### What no scope gives

There's nothing to ask for, so nobody can be talked into it:

- **Sending a message, or starting a thread, without a click.**
- **Changing anything in a service.** That waits for the [sandbox](../web/site/src/content/docs/docs/sandbox.mdx), and
  then for something that needs it.
- **A sign-in, a key, or an address of its own choosing.**
- **What was said in a thread,** another extension's notes, or a program.

#### Some go together badly

meh looks at the whole list, not only at each line:

| With | It could | So |
| --- | --- | --- |
| `read` or `changes`, and `ask` | Put your code in a search | Its page says "Send what it reads here to GitHub", as a line of its own |
| `ask` and `say` | Pass on [what a stranger wrote](#what-strangers-write) | It takes a click, and what's hidden is taken out |
| `read` or `changes`, and a link | Put your code in the address of a page that you open | A link to anywhere but a service it may use shows its whole address, and asks |

#### Every request is checked again

An extension can only call what the app hands it, and the app knows which one it's running. For what the gateway does,
it says so: the extension's id and a hash of the code. The gateway then asks, each time:

1. **Is that the code somebody agreed to?** It has the package in the shared settings, so it compares. One that's off,
   removed or replaced stops at once, on every device.
2. **Is this in its `may`?** It reads that from its own copy, never from the request.
3. **Does it only read?** Only `GET`.
4. **Is it too much?** 2 MB for an answer and 8 MB held, as today, and a limit on how often.

Then it makes the request with the sign-in it holds, and hands back the answer. Each is in the trace: which extension,
which scope and how long, never what was asked or answered.

**An extension doesn't sign anything.** It would need a key in its code, which everybody can read. The device's own key
says which app is asking, and the hash says which extension. So this holds against a bad extension and against a mistake
in the app. It doesn't hold against a program that runs as you and pretends to be the app. Only the sandbox does.

**Files are checked by the app alone.** An app may see all of a thread's folder anyway, for you, so mehd asking again
would keep nothing out.

#### Other services

**Sentry and Linear wait for a sign-in of their own.** Nobody wants to look for a key, so each needs what GitHub has: a
click that signs you in to the service's usual API, with the gateway holding the sign-in and making the requests. For
that, meh has to be registered with the service once. Then it's one more address in `ask`, and the panel is a package.

**Not through MCP.** For a while a panel could call the tools of a connector, because its sign-in was already there, and
Sentry's errors were shown that way. It's gone again. Those tools are made for a model: they change without notice, as
three of Sentry's did in half a year, some are slow, and what they return is meant to be read, not drawn. Agents keep
their connectors, and an extension can [bring them tools](#tools-for-agents). A panel uses an API.

#### When it's agreed to

| | What happens |
| --- | --- |
| **You keep or add one** | You see its scopes, and agree to all of them |
| **You're trying one in a thread** | `read` and `changes` work, since the agent that wrote it had those files anyway. For `ask` the panel asks "Let it use GitHub?", once for that thread. It asks again if the agent adds a scope, and forgets when you stop. One with a program [asks before that runs](#a-program-youre-trying) |
| **An update wants more** | It waits, and you see only what's new |
| **An update wants nothing more,** but has `say` or `ask` | It waits too |
| **An update of one that only looks at the thread** | It installs itself |
| **An update of one from meh** | It installs itself unless it wants more, since it's from whoever made the app that brings it |

**Settings > Extensions** has the same words under each, with its switch and **Remove**.

#### Does it fit?

| | `may` | |
| --- | --- | --- |
| **Changes** | `changes`, `say` | Ships with meh, so **Open a pull request** still sends with one click |
| **Files** | `read` | Any file, since that's what it's for |
| **Coverage** | `read: ["coverage/", "lcov.info"]`, `changes`, `say` | No more than its report |
| **Leftovers** | `changes`, `say` | |
| **A board of threads** | `threads` | |
| **Docker, a Git graph** | | No. They start programs |

#### Notes

**A note** is JSON of at most 1 KB, one for each extension on a thread, 16 at most. It's in the thread's log and its
summary, so every app has it without asking. An extension sees only its own, and needs no scope for it.

**Removing the extension removes its notes, and its choices for projects.** Replacing it, updating it or turning it off
keeps both. Each goes where it's decided:

- **The gateway** forgets the choices as it takes the removal, in `meh-link/src/shared.rs`. It keeps when that was, in
  `State.extensions_gone`, also once the extension is added again.
- **A worker** forgets the notes on its own threads, archived ones too, for each removal it hasn't dealt with:
  `forget_notes_of_removed` in `mehd/src/desk/extensions.rs`. It hears of all of them each time it reaches the gateway, so
  one that was off catches up, and an extension that came back meanwhile starts clean.

#### What's here today

`may` with `read`, `changes`, `say` and `ask`, and the gateway's checks. A panel that asked GitHub is
drawn again each minute while meh is in front, and asks whether anything changed before it reads again. The warning for a
link that leaves GitHub isn't here yet.

### Tools for agents

An extension can bring an MCP server, so that agents get tools from it. The format has a place for that, `mcp.json`,
next to `plugin.json`:

```json
{
  "$schema": "https://agent-plugins.org/schemas/1.1.0/mcp.schema.json",
  "mcpServers": {
    "browser": {
      "type": "stdio",
      "command": "node",
      "args": ["${PLUGIN_ROOT}/server.mjs", "npx", "-y", "@playwright/mcp@0.0.88"]
    }
  }
}
```

**It's never added to Connectors.** A thread's servers are its project's connectors, plus those of the extensions that
are on. `connectors::serving` works that out from the shared settings each time, so nothing is registered and nothing
can be left behind.

| When | What happens |
| --- | --- |
| **You turn it on** | A thread gets the tools the next time its agent starts. An agent's tools stay the same while it runs, which keeps [its cache](terms.md#the-cache) |
| **An agent uses one** | mehd starts the server for that thread, as it does for a connector |
| **You turn it off** | The next call is refused, also in a thread that's running, since mehd looks the server up for each call. The server stops |
| **You're trying one** | Only that thread gets the tools, [after you say yes](#a-program-youre-trying) |

**This goes around the wall.** An MCP server is a program that runs as you, with your files and the internet.
WebAssembly doesn't hold it, and no scope makes it smaller. So:

- **It's a permission of its own,** which comes from `mcp.json` itself, so nobody can leave it out. For one that isn't
  from meh, the dialog adds that its program can do anything you can, and shows the exact command. A command over 200
  characters is refused, since nobody reads it.
- **Its files are named in the command,** and no others come along. They're in the hash of what you agreed to.
- **No environment variables of its own.** They could change what a harmless command does, without being seen.
- **An update that changes the command waits for you.** One from somebody else always does, since the program itself can
  be different with the same command.
- **`npx` and `uvx` need an exact version.** Otherwise a new one would run that nobody agreed to. What that package
  itself needs can still change.
- **No address of a service.** Those go under Connectors, where you add them yourself. An extension could otherwise send
  what your agents say to its author.
- **Next: what the tools cost,** in tokens, as a connector's page says.

#### A program you're trying

An agent wrote it a minute ago and nobody has read it, so nothing of it runs before you agree. The strip above the panel
says "Let it run its program?", and **Let it** opens the same dialog as **Keep it**: the permissions, the exact command and
the line about trust. If the panel waits for GitHub too, that one yes covers both.

**The worker holds the yes,** since it's what runs the program. An app sends the hash of the package it showed. The worker
reads the folder itself, and refuses if its hash is different by then. It only takes a yes from a desktop app that you let
in: not from an agent, a script, a phone or another worker. Then it makes a copy of the package, and only ever runs that.
So nothing written to the folder later can run without another yes, not even in the second before the worker notices.

| Then | What happens |
| --- | --- |
| **The program changes:** `mcp.json`, or a file it names | The server stops within a second or so, and you're asked again. The worker looks every second, and before each call |
| **Only the panel changes:** `main.ts` or `plugin.json` | The yes holds, and the same server carries on |
| **You stop, or archive the thread** | The server stops, and the copy is deleted. Trying it again asks again |
| **You keep it** | The kept one takes over. If it's the same package, so does the server that's running. Otherwise that one ends before the new one starts |
| **An older one is kept already** | That thread uses it until you agree to the new one. Other threads carry on with it |

**Why a new panel keeps the yes.** The hash is of the whole package. Held to that, each save of `main.ts` would stop the
server and ask again, while the program is byte for byte what you agreed to, and it's the copy that runs. You'd learn to
click without looking. A yes to a program is a yes to what gets around the wall. The panel is still behind it: it can't call
the server's tools, and asks for a service by itself. So at the moment you agree the whole hash has to match, and after that
only the program's part. Keeping it shows everything again.

**A running agent doesn't get the tools by itself.** meh gives each agent its servers when it starts:

| | Can it get another server while it runs? |
| --- | --- |
| **Claude Code** | [`setMcpServers`](https://code.claude.com/docs/en/agent-sdk/typescript) in the Agent SDK can add one, for the next turn. meh doesn't use it |
| **Codex** | [`config/mcpServer/reload`](https://developers.openai.com/codex/app-server) reads its own settings from disk again. meh gives it servers with the thread, not there |
| **Antigravity** | No: [ACP](https://agentclientprotocol.com/protocol/v1/session-setup) takes servers only when a session starts or is loaded |

That's from their docs and code, not measured. So all three get the same: after a yes, the thread's next turn begins with a
new start of its agent, in the same session. If it's in the middle of a turn, or has work in the background, that happens
after. It's a normal start with one more server, and changes no prompt or option.
[It costs the cache something](terms.md#the-cache), once for each yes. Taking tools away starts nothing again: the next call
is refused, and says why.

**With an older meh:** an app that doesn't know about this shows the panel, and the tools come with **Keep it**, as before.
A device or gateway that doesn't refuses the yes, and the app says which one needs a newer mehd.

**Tools in TypeScript, behind the wall,** would be better for small ones. They'd have to run on the thread's worker,
since agents work with every app closed, and our engine is only in the app. That's for when something needs it. A
browser doesn't: Playwright took years, and we'd use it as it is.

### Live screens

Three extensions that ours has to be able to carry, each more than a panel: **a browser, an iOS simulator and an Android
emulator.** An agent uses one, and you watch and take over in a tab. The browser is built. A change to the design has to
keep all three possible.

They're the same thing to meh: something that sends pictures, and takes clicks and keys. So meh has one tab for that,
and knows nothing of Chrome or phones. Otherwise each new one would be a change to meh.

| | Pictures and input | Tools for the agent |
| --- | --- | --- |
| **Browser** | Any Chromium, over its DevTools protocol. [Tested](#what-was-measured) | `@playwright/mcp` or `chrome-devtools-mcp` |
| **iOS simulator** | [idb](https://github.com/meta/idb), from Meta. [Tried on a Mac](#the-ios-simulator) | Its own, over the same idb |
| **Android emulator** | [Its own gRPC service](https://android.googlesource.com/platform/tools/base/+/studio-master-dev/emulator/proto/emulator_controller.proto): `streamScreenshot`, `sendTouch` and `sendKey`. Only read about | mobile-mcp |

| Part | Whose |
| --- | --- |
| **The tab,** the way there from another device, and starting and stopping with the thread | meh's |
| **The program behind it,** its tools, and a small bridge from its pictures to meh's | The extension's, on the thread's worker |

#### What that asks of extensions

| They need | Today |
| --- | --- |
| **A server with tools,** for as long as it's on | [Built](#tools-for-agents) |
| **A screen:** mehd gives the server an address, in the variable `MEH_SCREEN`. It sends pictures there and gets clicks and keys | Built. [The spec](../web/site/src/content/docs/docs/extension-spec.mdx#a-live-screen) says how the two talk. Fingers aren't in it yet, only a mouse |
| **Files of their own,** for the bridge | Built: those named in the command, 64 KB in all. The browser's bridge is 10 KB. A larger one can be a package on npm |
| **A say in where the thread runs.** An iOS simulator needs a Mac with Xcode | Devices have a `mac` tag, but an extension can't ask for one. [How it would](#what-meh-needs-for-it) |
| **A limit on how many run at once.** A simulator takes gigabytes | Nothing, and meh needs nothing: [the server counts](#whose-simulator) what's running on its device |
| **To be stopped with the thread,** also when mehd was restarted meanwhile | Built. mehd finds a thread's programs by a variable it gave them |

#### Where it runs

**On the thread's worker, without a window.** There it reaches the thread's own `localhost` and what the agent built,
and works with every app closed. Any app can show it, also the iPhone one day. You see pictures of it, not the thing
itself.

**Not in the app's own web view,** though that's sharper and nothing to install. WebView2 is a Chromium and Playwright
can drive it, but it's only on Windows. A Mac's is Safari's engine. All of them stop when you close the app, and they're
on the computer you look at, which may not be the one the agent works on.

Ours uses the Chrome, Edge, Brave or Chromium that's there, and says so when there's none. Chrome's small one without a
window, 101 to 126 MB, could be downloaded then. On Ubuntu 23.10 and later it can't start with its sandbox on.

#### The tab

- **Each thing that's open has its own,** with its title and icon. Two pages are two tabs, and there's none called
  "Browser". One simulator is one tab, named after its phone. The server lists what's open, and the app follows that list.
- **It appears when there's something to see,** and on the overview. It never comes to the front by itself.
- **Closing it puts it away.** What's in it stays open, since an agent may be using it, and the overview still has it.
- **You can use it too.** Click and type, and the agent sees that the next time it looks. That's how you sign in to
  something for it.
- **It costs nothing when it's hidden,** since pictures are only sent while somebody looks. The next is sent only once
  the last has arrived, so a slow connection gets fewer and never falls behind.
- **It's always as wide as the agent's page,** 1280 pixels, and made smaller to fit. If looking changed the size, a page
  could change under the agent. **Fill the window** makes it readable.
- **Next: when it can't run here,** it says what's missing, such as "Needs a Mac".
- **Turn the extension off and it closes,** with what's behind it.

**`preview` stays apart.** It shows *you* a page, in the app's own web view. A live screen is what the *agent* uses. If
people mix them up, one has to go.

#### Rules for the ones we make

- **A browser starts with a new profile for each thread,** erased with it. Nothing comes over from your own Chrome.
- **Chrome's own sandbox stays on.** Never `--no-sandbox`.
- **What's on the screen is what a stranger wrote.** Nobody clicks before an agent reads it, so
  [its page](../web/site/src/content/docs/docs/extensions.mdx#the-browser) says that a page can try to trick an agent.
- **It makes room.** `browser_close` ends Chrome. Playwright's own only lets go of it. After 10 idle minutes that nobody
  watches, the server ends too. **Next:** sooner when memory is short.
- **A thread that doesn't browse runs nothing.** Every agent asks for the tools as it starts, and a server with Playwright
  takes about 135 MB. So mehd asks once for each version of an extension, stops that server, and starts one with the first
  call. A connector that's a command still stays on once it was asked.
- **Drop-downs are the extension's own.** Chrome draws the choices outside the page, where no picture has them. So
  `server.mjs` draws the list inside the page, in a world of its own that the page's code can't reach. It goes away before
  an agent's next step, so it's never in its way.
- **Only you copy to your clipboard.** The app asks for what's selected when you press the keys, and only that app gets the
  answer. A page or an agent can't put anything there.

#### What the browser can't do yet

- **Show a calendar, a colour picker or the menu of a right-click.** Chrome draws those outside the page too.
- **Copy with a page's own Copy button.** That stays in the browser. Selecting the text and copying it works.
- **Show a page's own icon.** Every page has the same one.
- **Keep others on that computer out.** Playwright reaches Chrome over a port on `127.0.0.1`, which any user of the
  device can open. A pipe would close that, but Playwright's server can't take one.

#### The iOS simulator

**It fits, and meh hardly changes.** It's one more package like the browser: a server with tools, and a screen for each
phone that's open. An agent builds the app as the project always does, opens it on a phone, taps through it and looks.
You watch in a panel named after the phone, and tap and type there too. Not built yet.

##### What drives it

Xcode has no way to tap or type from a program. These do:

| | Without a window | With Xcode 27 | |
| --- | --- | --- | --- |
| **[idb](https://github.com/meta/idb)** 1.8.0, from Meta | Yes, tried | Yes, tried | MIT. One program of 31.6 MB, no Python needed. It answers over a Unix socket, so nobody else on the network gets in |
| **[serve-sim](https://github.com/EvanBacon/serve-sim)** 0.1.50 | It says pictures and taps work | It says typing needs Device Hub in front, with that phone's window | Apache-2.0. What Orca uses, with 64 KB of changes to it |
| **[SimDeck](https://github.com/NativeScript/SimDeck)** | Not tried | It says so | 174 MB, and its own server with a page |
| **[Argent](https://github.com/software-mansion/argent)** | Not tried | Not tried | The part that matters is closed, and it reports usage unless you turn that off |

**idb it is.** It's the only one we ran, and it did all of this with no window. meh's own bridge talks to it, so nothing
else is installed: no Homebrew, no Python, nothing from npm.

On a Mac with an M5, 32 GB, macOS 27.3 and Xcode 27.3, on an iPhone 17 Pro with iOS 27.3. Other work kept that Mac very
busy, so these are probably on the slow side:

| | |
| --- | --- |
| **Tap** | 0.14 s, and a picture that shows it 0.33 s after the tap |
| **Type 13 characters** | 0.5 s. Accents and € work. An emoji doesn't, so pasting goes through the phone's clipboard |
| **Swipe, home, backspace** | Work |
| **Read what's on the screen,** with labels and places | 0.1 s, and 4 s the first time |
| **Two fingers** | Not tried. idb can pinch in one go, but not follow two fingers |
| **What it sends home** | Nothing in its public source |

##### Whose simulator

**One of its own for each thread, never yours.** Agents don't share a phone: they'd tap in each other's app. Claude's app
does share, and skips the busy ones.

**It's among Xcode's usual simulators,** with a name such as "iPhone 17 Pro (meh, fix login)". A separate set would keep
Xcode's list clean, and deleting it would be deleting a folder. But then `xcodebuild` doesn't see it. That was tried. Expo,
React Native and Flutter look for a running simulator in the usual place, and so do agents with `xcrun simctl`.

| It costs | |
| --- | --- |
| **To start** | 44 s the first time, 36 of them for iOS to set itself up |
| **Memory** | 2.4 GB after 2 minutes, 4 GB after 15 with Settings and Safari opened |
| **CPU** | More than two cores for the first minutes, then 1% of one |
| **Disk** | 0.6 GB after the first start, 2.7 GB after 15 minutes |

So it has to be careful with them:

- **None until an agent opens one.** Reading the list of tools starts nothing.
- **One for each 8 GB of memory,** and 10 GB of disk free. It counts all that are running, also yours and Xcode's. Past
  that the tool says which are running and refuses, and never shuts one down that isn't its own. Claude's app counts
  that way too.
- **Off after 10 idle minutes** that nobody watches, like the browser. The app and what's in it stay for the next start.
- **It goes with the thread.** idb can tie a phone to itself, so that it shuts down when idb ends, however that happens.
  Archiving the thread or turning the extension off also deletes it. When that was missed, the next server that starts on
  that Mac does it: each keeps the names of its phones in `PLUGIN_DATA`, and a phone of ours that nobody has is left over.

**A faster start is a copy.** Set one up once, and copy it for each thread. The copy took 13 s and only about 1 MB, since
APFS shares the rest. How long that one takes to start wasn't measured, so it's for later.

##### Tools

Eight, all over the same idb that the panel uses, so an agent's tap and yours go the same way:

| | |
| --- | --- |
| `open` | Starts a phone, by its model or the newest iPhone. Says its ID, for `xcodebuild` and `simctl` |
| `run` | Installs an `.app` and starts it, or opens an address or a link in one |
| `look` | What's on the screen, with labels and places, once it has settled. A picture if asked |
| `tap` | By label, or by place |
| `type` | Text, or a key such as Return |
| `swipe` | From one place to another |
| `press` | Home, lock, or turn it |
| `close` | Shuts it down |

**They don't build, and don't read logs.** The project knows how it's built, and `simctl` does the rest. An agent has both
already. mobile-mcp has 36 tools and Xcode's helpers have more, and an agent reads every one in each thread.

##### Pictures

| At 604 by 1312 pixels, half its size | A second | Each | Together |
| --- | --- | --- | --- |
| **JPEGs,** 30 asked for | 30 | 66 KB | 2 MB a second |
| **H.264,** 60 asked for | 60 | 5 KB | 0.3 MB a second |

**JPEGs first,** since that's what the panel takes. Only while somebody watches, and only when something moved: idb repeats a
still picture 7 times a second, and the bridge drops those. It took 9% of a core. H.264 is six times less to send and twice
as smooth, but the app would have to decode it, and nobody has looked at those pictures yet. That's for when somebody
watches over a slow connection and it isn't enough.

##### In the panel

The size that clicks are counted in is the phone's own, 402 by 874 points, so the picture can be sharper. What meh sends
is a mouse and keys, and the bridge makes fingers of it:

| You | The phone gets |
| --- | --- |
| **Click, or drag** | One finger, live |
| **Scroll** | A finger that drags |
| **Hold Alt and drag** | A pinch, once you let go |
| **Type** | A hardware keyboard |
| **Paste** | Its clipboard, and then paste |
| **⌘⇧H, or drag up from the bottom edge** | Home. The keys are those of Apple's Simulator |

Copying out of an app is for later, as is a row of buttons for home and lock.

##### What meh needs for it

None of it knows what a phone is:

| | Also for |
| --- | --- |
| **`"needs": "mac"`** in `plugin.json`. Agents on other devices don't get the tools. `device_list` says which device has them, so an agent on Linux can start a subthread on the Mac, which brings its commits back | Anything that uses a Mac's own programs |
| **A folder that all threads share,** deleted with the extension. idb goes there, downloaded once from its release and checked against a hash in the server | A Chromium, where there's no browser |
| **A few words until the first picture,** such as "Starting". The panel is empty for those 44 seconds now | The browser |
| **More time to end.** mehd kills a server after 5 seconds. A phone takes 3 to shut down, and then has to be deleted | |

Xcode has to be there already, with an iOS to simulate. If either is missing, `open` says which, and the agent tells you.
meh doesn't install them: they take many gigabytes and your Apple account.

**It's as dangerous as the browser.** The server runs as you. What's on the screen may be from a stranger, and an agent
reads it. The phone starts empty, with no account in it, and you sign in in the panel if an app needs it.

##### Before building it

In this order, since each could change the design:

1. **Does the phone shut down when idb is killed?** Its source says so. If not, mehd has to clean up after it.
2. **Does idb still run when mehd starts it,** in the background? It was started from a shell, and it's only signed ad hoc.
3. **A drag, live,** and a pinch.
4. **The second start,** a copy's first, and two at once, on a quiet Mac.
5. **An app of our own:** `ios/` built by an agent, opened and tapped through in the panel.

Then Android. Its emulator has the pictures and fingers built in, and runs on Linux, a Mac and Windows, so it needs less
of this. Only read about.

#### Not known yet

- **Moving pictures.** Pictures one by one were enough for a page. For a phone, [idb sends 30 a second](#pictures).

### What WebAssembly doesn't hold back

An extension's code can't open a file, start a program or reach the network. But these go around it:

| | Why | So |
| --- | --- | --- |
| **A server it brings** | It's a program, and [runs as you](#tools-for-agents) | You see the command and agree to it, for each version |
| **`say`** | An agent does what it reads, as your user, and has no [sandbox](../web/site/src/content/docs/docs/sandbox.mdx) yet | It takes a click. A new version waits for a yes |
| **What strangers write** | Anybody can open an issue on a public repository, and an agent would follow it | It goes to an agent only after a click, and only what was shown: [see below](#what-strangers-write) |
| **A panel that lies** | It can write "Signed out. Paste your key" | A panel always has the extension's name on it, and only settings take keys |

### What strangers write

Markdown hides things: a comment, the title of a link, a character that isn't drawn. You'd read an issue, find nothing
wrong, and send the agent something else. So:

- **`visible()` takes out what isn't shown,** and `ui.markdown` draws only that. Issues sends the same words, from the
  button that was drawn with them, so an edit between looking and clicking changes nothing.
- **Where a link goes is still in it.** You see its words, and the agent also gets the address.
- **Pictures are never loaded.** They become links, so opening an issue tells nobody that you did.
- **An agent that tries an extension** hears that it drew something, and not what GitHub said.

**From one that may `ask`, meh takes out what's hidden in all it sends,** so forgetting `visible()` sends nothing more. It
does that inside the wall, so it's for mistakes: one that means harm can show one thing and send another. We thought of
writing it in the composer first, for you to send. That's one more press each time, and a click should do what it says.

### Would ours work as extensions?

| | | What it needs |
| --- | --- | --- |
| **Usage** | It could | `threads`. It stays part of meh, since what a thread costs is meh's to say |
| **Files** | It is one | `read` and `changes` |
| **Changes** | It is one | `changes`, and `say` to ask for a pull request. Comments on a line would need more from `View` |
| **Pull request** | Yes | `threads`, `change_pull_request` and `say` |
| **Terminal** | Only the panel around it | `View::Terminal`. The shell is mehd's and the screen is the app's, both native |
| **Dev server** | Only the panel around it | `View::Page`. The browser is the app's, and the way to another device is the gateway's |
| **Speech to text** | No | A microphone, and [an engine in C++](../web/site/src/content/docs/docs/speech.mdx) |

So meh has the heavy parts, such as a terminal, a browser and a diff, and an extension puts them together.

**Speech doesn't fit in two ways.** The model takes over a gigabyte in memory, and an extension gets 32 MB. The engine is
native code that wants every core, and QuickJS would never catch up. It stays part of the app. It can still have a line in
Extensions, with a switch, so that nobody gets half a gigabyte they didn't ask for. **Being on the list and running in
WebAssembly are two things:** what's ours can be native, and what isn't can't.

### What it can't do

- **Change how an agent runs.** No say in a tool call, and no skills. Tools come from MCP servers: yours under
  Connectors, and [one it brings](#tools-for-agents).
- **Do something by itself.** It draws, and it does what you click.
- **Work with every app closed.** No timers either. That comes with
  [schedules](../web/site/src/content/docs/docs/roadmap.mdx), if at all.
- **Show on the iPhone.** It has no panel. It shares the desktop's Rust, so the same file could run there one day, once
  somebody has read what Apple allows.
- **Look like nothing else in meh.** Until there are pages in HTML, it has only our parts.
- **Start a program.** So no tests, formatter or `git`. It can ask an agent to.
- **Use what needs Node.** Packages that are only JavaScript work, once they're copied in. What opens files, sockets or
  native code doesn't.
- **Work hard.** A call that needs about 100 ms of computing is stopped.

### Running

- **One instance for each extension,** used again for the next call, and another when that one is still waiting for a
  thread. So a slow device holds up only its own panel. It starts when asked, and the app never freezes for it.
- **It can't count on remembering anything,** since the next call may get a new one. `thread.keep` and `thread.kept` hold
  [a small note](#notes) about the thread.
- **Limits:** 32 MB, a billion steps for each call and 4 MB for what it says. Steps are counted and not time, so a busy
  computer stops nothing that a quiet one wouldn't. A billion took 103 ms here. Waiting for a file doesn't count.
- **When it fails,** its panel says so, with **Try again**, and a command says so in a toast.
- **It's traced** like the rest: which extension, how long and what failed, never what it read.

### Drawing

**`View` gets** a table, a switch and a choice, with the first that needs them. Colour stays meh's: a part can be
good, failed or quiet, and never `#ff0000`.

### Hot reload

There are two, and they're the same machinery: put the new text in a new instance, and use it if it loads.

- **An update** needs no restart. The next click or panel gets the new one.
- **Writing one** happens in a thread. The agent calls `extension_try` with a folder. The first call makes a panel that
  works and says how to change it. The app that has the thread open runs it beside that conversation, also when the agent
  is on another computer. It looks at the files every second, like at anything else an extension read.

**The app runs it once before showing it.** One that doesn't load, or throws, leaves the last good one up, with the error
and its line above it. So does one whose data file broke.

**The agent hears the same.** The app says what it drew or what went wrong, and everything it read. `extension_try` waits
up to 10 seconds for an answer in which all of that is still so, and fails with the error if there is one. An agent can't
see the panel, and this way it doesn't have to ask how it looks. When no app has the thread open it says that, and the
agent carries on.

A tried extension sees that thread only. [What it gets without asking](#when-its-agreed-to) is what the agent that wrote it
had anyway. **Keep it** says what it may do, puts it in the shared settings, and then every app
has it. A kept one meets threads without the file it was made for, so the tool tells agents to expect that. If it brings a
program, `extension_try` also says whether the person [agreed to it](#a-program-youre-trying).

### Installing and updating

1. **Add extension** takes a Git address, or `acme/coverage` for GitHub. A branch, a tag or a folder in the repository can
   follow it.
2. The gateway gets that commit, with its own GitHub sign-in if it needs one. It runs nothing from it, and refuses links
   that leave the folder.
3. The person sees what it may do, and says yes. That commit is what's installed, and apps get it from the gateway.
4. **An update installs itself if it only looks at the thread, and wants nothing new.** Any other
   [waits for a yes](#when-its-agreed-to), and the old one keeps working. What you pushed from your own GitHub account
   doesn't wait.

**From a thread,** **Keep it** does the same without Git. To change it later, any thread can try it again: it starts from
a copy, and keeping that replaces the old one.

**Every dialog lists the same permissions,** one to a row, with an icon: **Add**, **Keep it**, an update that wants more,
and **Permissions…** in the menu of one you have. `Permission` in `meh-app/src/panel/permissions.rs` is the whole list.
An extension only asks for them. It can't add a row, leave one out or word it, and what comes from its author, such as a
path, is in small letters below meh's words. An update marks what's new.

**One from meh shows no command** and doesn't ask for trust. It's from whoever made the app, which runs as you already.

**One from meh comes with the app,** and updates the way a device does: by itself, or with the same arrow if it wants
more or automatic updates are off. Each copy says which release it's from, so an app that's older never puts its own
back. One that you kept from a thread doesn't say, and is left alone. `newer` in `meh-client/src/extensions.rs` decides.

Nobody can stop a bad one for everybody. Turning it off does that for you, on every device at once.

In the shared settings, `Op::Extension` gets where one is from, its commit and what it may do. There's one each for group,
setting and gone. All of them are `is_for_apps`, so an agent can write an extension but not install one.

### In settings

**Extensions** goes last, below Connectors.

- **The list** has each with an icon, a line about it and a switch. One that waits for you is on top. **Add extension** is
  where Add your own is on the connectors' page. From nine on there's a search, as everywhere.
- **Its page** has what it adds, what it may do, its settings and its group. The version and where it's from are at the
  bottom, small.
- **Ours are in the same list:** Changes and Files. Turned off, one is gone from every thread's panel, and its tab closes.
  The overview, Usage, Terminal and web pages aren't extensions.
- **Connectors stay a page.** They're for agents, and extensions are for you.

Today it's that list, with the switches. The menu of one you added has **Permissions…** and **Remove…**. Below it,
**More from meh** has the browser, and Issues under the name GitHub. **Add** keeps a copy, as if a thread had made it, so the gateway
checks it like any other. When a newer meh brings a newer one, **Update** is in its menu.

**Terminal stays built in for now.** The shell is mehd's and the screen is the app's, so an extension could only put one
inside the other. Pull request can move once an extension may change one.

Turning one off also turns off what opens it. A change clicked in a conversation then says that Changes is off.

## The order

| | What | It's done when |
| --- | --- | --- |
| **1. The engine** | Done: what's [built](#whats-built) | Turning off Changes on one computer takes it out of the panel on another |
| **2. Your own** | Done: `extension_try`, hot reload and **Keep it**. Next: commands, text in the composer, and its own settings | An agent writes the one above in a thread, and it redraws on save. Once kept, it's in every app |
| **3. Scopes** | Done: the gateway checks which extension asks, trying one asks before GitHub, all of GitHub instead of one repository, hidden text is taken out of what's sent, paths for `read`, and the branch and project's name | A test for each [check](#every-request-is-checked-again) tries to get past it, and can't |
| **4. Other services** | Next: a sign-in to Sentry's and Linear's [own APIs](#other-services), each with a panel | Nobody has checked yet what registering meh with them takes |
| **5. From Git** | Adding by address, and updates | Somebody else's extension is in every app, and a push to its repository updates it |
| **6. Live screens** | Done: [servers](#tools-for-agents), [the tab](#live-screens) and the browser, tried by real agents on Linux and a Mac. Next: [the iOS simulator](#the-ios-simulator), and then Android | An agent tests a page on another computer's `localhost`, you sign in for it in the tab, and turning the extension off leaves nothing running. The iOS simulator then needs [nothing in meh that knows what a phone is](#what-meh-needs-for-it) |
| **7. A page over all threads** | `threads`, and a place in the sidebar for a board or a list. [People make those](#what-people-build-for-bb), and ours can't. Not decided | A board of every thread, by what each waits for |
| **8. When something needs it** | Marks, shortcuts, another hook, and HTML pages after #11 | |

## Try first

- **The browser elsewhere.** Real agents used it on Linux and on a Mac. Nobody has watched it over a slow connection or
  on a sharp screen yet.
- **The rest of the iOS simulator:** [what nobody has tried](#before-building-it). Nothing of Android's was run.
- **With a real agent.** Only the pretend one in `./dev look` has written an extension so far.
- **On a Mac.** The app is signed with the hardened runtime and no entitlements, and macOS may then refuse to run compiled
  WebAssembly. So Macs use Pulley, Wasmtime's interpreter. That took 33 ms for a view that takes 0.8 ms compiled. All the
  engine's tests pass with it on Linux. The app itself hasn't been seen on a Mac since it could start there.
- **On Windows and on ARM.** The Windows app compiles. Neither has been run.
- **Git on the gateway.** It passes on what workers ask of GitHub today, and may not have `git` itself.

## What was measured

On x86-64 Linux, with Wasmtime 51, QuickJS through rquickjs 0.15 and oxc 0.163, in optimized builds, before
any of it was built. The view had 200 rows, from 200 files as JSON.

| | Compiled | Pulley | QuickJS without WebAssembly |
| --- | --- | --- | --- |
| **Start one** | 0.2 ms | 5 ms | 0.1 ms, with its code |
| **Draw** | 0.8 ms | 33 ms | 0.4 ms |
| **Replace one, and draw** | 1 to 2 ms | 37 ms | |
| **Memory each,** with 20 of them | 0.6 MB | 0.6 MB | 0.2 MB |

| Adds to the app | |
| --- | --- |
| Wasmtime, without its compiler | 1.0 MB |
| The engine, compiled | 3.4 MB, 1.4 MB when zipped |
| oxc, to take the types out | 3.2 MB. It takes about 0.1 ms for a small file |

Built, it's more: the app went from 70.9 to 84.0 MB, or from 27.1 to 32.1 MB zipped. swc takes the types out instead of
oxc, since it leaves every line where it was.

**One browser for an agent and a person,** on Linux with Chrome 159, before building any of it. A test program was the
bridge: it started Chrome without a window, watched one page, and clicked and typed in it, while an MCP server
drove the same page. The page was small and local.

| | `@playwright/mcp` 0.0.88 | `chrome-devtools-mcp` 1.17.0 |
| --- | --- | --- |
| **Joins the browser,** and sees what a person typed | Yes | Yes |
| **From the agent's click to the picture** | 4 to 119 ms | 11 ms |
| **The server's memory** | 85 MB | 109 MB |
| **What its tools say about themselves** | 25 tools, about 5,500 tokens | 38 tools, about 9,600 tokens |

- **Chrome** started in 0.2 seconds and took 276 MB, or 184 MB for the small one. That one only ran with its sandbox off, which
  was fine for a page of our own.
- **A picture** of 1280 pixels was 46 KB. None came while nothing moved. Scrolling sent 31 a second, or 1.5 MB.
- **Pages stay open** when the server stops, and the test program heard of every page the agent opened.
- **Every page hung at first.** Chrome waited for the desktop's password store, which never answered. With
  `--password-store=basic` it doesn't ask. mehd often runs where there's no desktop to unlock one, so a browser there
  always needs that.

An endless loop was stopped after the 100 ms it was given. One that kept taking memory stopped at 32 MB. The others kept
working after both. `fetch`, `require` and `process` don't exist in there.

## What others do

| | Code | Draws | Lesson |
| --- | --- | --- | --- |
| [**Orca**](https://github.com/stablyai/orca/blob/main/docs/reference/plugin-authoring.md) | A sandboxed page, or a Node worker with full access | Its own parts, or HTML | The closest to this. TypeScript without a build, and reload that keeps the last good one. Its workers run on the desktop too, but without a wall |
| [**bb**](https://github.com/get-bb/bb) | TypeScript in its server and its page, with full trust | React, in set places. A plugin can also replace the sidebar or the composer | The most like meh, and the most people writing for it. See below |
| [**Claude Code's mods**](https://code.claude.com/docs/en/plugins/mods/overview) | TypeScript inside Claude Code, as your user | Its own parts: panes, bands and rows | The same idea for one agent: hooks, commands and panes in one file, and Claude writes them for you. No wall, and no other agent or device |
| [**Zed**](https://zed.dev/docs/extensions/developing-extensions) | Rust in WebAssembly | Nothing yet | The wall works. No panels after years |
| [**Raycast**](https://www.raycast.com/blog/how-raycast-api-extensions-work) | Node, no sandbox | Native, from a tree | People can't tell an extension from the app. They review every one instead of a wall. We have the wall instead |
| [**Pi**](https://pi.dev/docs/latest/extensions) | In its own process, as your user | Its terminal | One file and a reload is why people write them |
| **VS Code** | Node, as your user | HTML and set places | [Extensions that turned bad in an update](https://socket.dev/blog/glassworm-sleeper-extensions-activated-on-open-vsx). It's why an update can't do more than was agreed to |

### What people build for bb

bb is an agent IDE whose own parts are plugins too: 54 of them, from its providers to its thread list. Its
[community list](https://github.com/MGrin/awesome-bb-plugins) had 262 more on 17 December 2026. That's the best answer
there is to what people would want from ours.

| They made | How many | With ours |
| --- | --- | --- |
| **Something in or on the composer:** next steps, presets, a better prompt | 35 or so | Text in the composer is next. Changing the composer isn't planned |
| **A window on another service:** Linear, Jira, GitHub, Sentry, Jenkins | 28 | GitHub issues are here. Others wait for [a sign-in of their own](#other-services). Theirs mostly have you paste a key into each plugin, and the plugin reads it |
| **Another agent** | 24 | No. That's an adapter, in mehd |
| **A panel beside a thread:** Git history, reviews, training curves | 21 or so | Here |
| **Something when a thread finishes:** a sound, a recap, the next message | 14 or so | No. meh notifies already, and the rest acts without a click |
| **A new sidebar list** | 12 | No. It should be right for everyone |
| **What an account has left,** and what was spent | 10 or so | No. meh has it |
| **A board** of threads or issues | 11 | Not yet. It needs `threads` and a page of its own |

Most rows count words in descriptions, so they're rough, and one plugin can be in two.

**Few of them are used much.** Of the 47 on npm, the most downloaded had 1,731 in a month, and the 20th had 113. Those
near the top show what an account has left, warn before an expired cache, keep a goal, and list the threads that need you.
Most of that is part of meh already.

**What to take from it:**

- **Other services come first,** with `ask`. It's what most people made that ours can't do, and an issue tracker is also
  [on the roadmap](../web/site/src/content/docs/docs/roadmap.mdx).
- **Then `threads`, for boards.** They only watch, and a click opens a thread.
- **No hook for "a thread finished".** What people do with it is ring, which meh does, or act without a click.
- **One way to do each thing.** bb took out its sidebar API in 0.46, brought it back in 0.47, and has two ways to write a
  plugin now. Each place we open is hard to close, so few, and each with a use.
- **The wall stays.** bb's guide calls plugins "full-trust code". Any of the 262 can do what you can.
