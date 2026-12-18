# Extensions

A proposal, from 17 December 2026. Nothing here is built. It replaces "Plugins" in [design.md](design.md#plugins), and
what people are told is on [the plugins page](../web/site/src/content/docs/docs/plugins.mdx). Numbers are
[measured](#what-was-measured), and what's still a guess is under [Try first](#try-first).

## The short answer

- **An extension extends the app:** its panel, its menus and its search. It never changes how an agent runs.
- **Its hooks are the few our own panels need,** such as "the files changed", and [they only watch](#hooks). Changing
  something takes a click.
- **What agents can do comes from MCP servers.** You add your own under Connectors, and meh's MCP proxy gives them to
  every agent. That's there already, and stays apart from this.
- **It's a folder** in the open [Agent Plugins](https://agent-plugins.org/specification) format, with our part in
  `tools.meh/`.
- **Its code is TypeScript, not Rust, and it runs inside WebAssembly,** in the desktop app. No build step, and a save
  shows up in milliseconds. It can reach only what the app hands it.
- **It draws with meh's own parts.** It returns a `View`, as our panels do today.
- **People write their own, or add one from Git.** There's no catalog and nobody reviews them, so the wall and what a
  person agreed to are all there is.
- **The gateway owns everything shared:** what's installed, what each may do, its keys and its requests.
- **Settings > Extensions lists them,** ours and yours.

## What's there already

| | Today | What's in the way |
| --- | --- | --- |
| **Knowing about threads** | The app has every thread's `Summary` in its `Index`, and hears each change as `News`: running, waiting for you, failed, its pull request, its tokens | Nothing |
| **Doing something about it** | `ThreadCommand` has all of it: send, pin, rename, archive and more | Nothing says that an extension sent it for you |
| **Menus and search** | Both are lists of `Line`: a name, a key and what it does | Each list is put together in Rust |
| **Panels** | `Panel` in `mehd/src/panels.rs`: a name, an icon, a line for the overview, and `act`, which takes JSON and returns a `View` | They're only in mehd. `ALL` is a fixed array |
| **Drawing** | `View` in `meh-proto/src/ui.rs`, 15 kinds. The app draws them without knowing whose they are | A kind the app doesn't know fails the whole answer, and app and mehd can be different versions |
| **Sharing** | Connectors are in the shared settings, with groups, and only clients can change them | Nothing. Extensions work the same way |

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

meh reads only `plugin.json` and `tools.meh/`. The rest is for agents, and extensions aren't. What using the format gets
us is that one repository can hold an extension for meh and a plugin for Cursor or Codex, and room to read more of it
later.

### Where they come from

| | For | Against |
| --- | --- | --- |
| **A Git address, or a thread that wrote one** (this) | Nothing to run or review. A private repository works like any other | Nobody has read it. People hear of one the way they hear of any repository |
| **A list we review** | Somebody has read it | That's a job, for every version of every one. We won't |
| **A service with accounts** | One place to look | Uploads, moderation and stolen accounts. Open VSX was hit through [what looked like a publisher's stolen access](https://socket.dev/blog/glassworm-loader-hits-open-vsx-via-suspected-developer-account-compromise) |

## How it works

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

An extension is named after the repository it's from, `acme/coverage`, so nobody can use a name that isn't theirs. One
that was kept from a thread has only its own name.

### What it can add

| | Where | When |
| --- | --- | --- |
| **A command** | Search, a thread's menu, or both | First |
| **Text in the composer,** for you to read and send | The composer, from a command | First |
| **A panel** and its line on the overview | The panel | First |
| **Settings** of its own | Its page in settings | First |
| **A mark on a thread** | Its row in the sidebar: one icon, with a tip. No text and no count | With the first that needs it |
| **A shortcut** | You choose it, on its page. It can't bring one | With the first that needs it |
| **A page** in HTML | The locked frame | After [#11](https://github.com/dcramer/meh/issues/11) |

Themes and editors aren't here. Nobody has asked, and each is a promise to keep.

### Hooks

**A hook goes in when something real needs it, and not before.** So these come from the panels we have. Each redraws today
2 seconds after the thread's log grows, which is a guess, and sometimes a wrong one.

| Hook | Who needs it | What it has today |
| --- | --- | --- |
| **Files changed,** or the folder went away | Changes, Files, and any coverage panel | Only the log. An edit from the terminal or your editor doesn't show until the thread does something |
| **Pull request changed** | Pull request | The app hears it |
| **Tokens changed,** also a subthread's | Usage | The app hears it |
| **What runs in the background changed** | Terminal, for its line on the overview | The app hears it |
| **The dev server started or stopped,** or an agent showed a page | Dev server | mehd tries the port each time it's asked. Nothing says so when it opens |
| **Open this** | Files for a file somebody clicked, Changes for a change, Terminal for its shortcut | The app knows the three by name |

So two are missing, files and the dev server, and mehd has to send them. "Open this" has to stop being a list of names.

**The first five need no handler.** An extension hears about what it read: one that called `thread.changes()` is drawn
again when the files change. Nobody has to list events, or forget one. "Open this" is a function, since it brings
something along:

```ts
opens: { file: (thread, path) => ({ path }) },
```

What it returns is what its panel is drawn with. If two extensions open files, you choose which one does.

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

### What it may do

Nothing, until it says so in `may` and a person agrees. Agreeing is what installs it, and what they agreed to is what's
kept in the shared settings. The app checks that copy and never the manifest, so an update can't help itself to more.

| `may` | People read | It gets |
| --- | --- | --- |
| `threads` | See your threads | Their names, state, tokens and pull requests |
| `say` | Send messages to agents | Messages to a thread, and new threads, after a click |
| `read: [globs]` | Read `coverage/` in a thread's folder | Those files and what's in those folders, never through a link that leaves the thread's |
| `changes` | See what a thread changed | The changed files and their diffs |
| `change_pull_request` | Comment on, approve and merge pull requests | The same, done by the gateway. meh asks before each, in its own words |
| `ask: [hosts]` | Connect to api.codecov.io | A request, made by the gateway |

`read` or `changes` together with `ask` means it can send those there, so its page puts them in one sentence. Reading
conversations, and pinning or archiving threads, wait for something that needs them, like any hook.

**No request leaves the app.** The gateway makes them, as it does for GitHub: one `Source`, held in a `Kept`, so ten
threads ask once. It adds the key itself and the extension never sees it. It refuses addresses on this computer, the local
network and Tailscale, also after a redirect or a DNS answer. Without that, an extension could knock on every door the
gateway can reach. Requests only read at first.

### What WebAssembly doesn't hold back

An extension's code can't open a file, start a program or reach the network. But these go around it:

| | Why | So |
| --- | --- | --- |
| **`say`** | An agent does what it reads, as your user, and has no [sandbox](../web/site/src/content/docs/docs/sandbox.mdx) yet | Its page says "Agents follow what it says". A new version waits for a yes |
| **A panel that lies** | It can write "Signed out. Paste your key" | A panel always has the extension's name on it, and only settings take keys |

### Would ours work as extensions?

| | | What it needs |
| --- | --- | --- |
| **Usage** | Yes | `threads` |
| **Files** | Yes | `read`, for everything |
| **Changes** | Yes | `changes`, and `say` to ask for a pull request. Comments on a line would need more from `View` |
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

- **Change how an agent runs.** No say in a tool call, and no tools or skills. Tools come from your own MCP servers,
  through Connectors.
- **Do something by itself.** It draws, and it does what you click.
- **Work with every app closed.** No timers either. That comes with
  [schedules](../web/site/src/content/docs/docs/roadmap.mdx), if at all.
- **Show on the iPhone.** It has no panel. It shares the desktop's Rust, so the same file could run there one day, once
  somebody has read what Apple allows.
- **Look like nothing else in meh.** Until there are pages in HTML, it has only our parts.
- **Start a program.** So no tests, formatter or `git`. It can ask an agent to.
- **Use what needs Node.** Packages that are only JavaScript work, once they're copied in. What opens files, sockets or
  native code doesn't.
- **Work hard.** A call that takes 100 ms is stopped.

### Running

- **One instance for each extension in each app,** and one more for each thread that tries one out. It starts
  when asked. Drawing never waits for it.
- **Nothing is remembered in it.** `thread.keep` and `thread.kept` store JSON on the thread's worker, up to 1 MB, so every
  app sees the same.
- **Limits:** 32 MB, 100 ms of work for each call and 1 MB for each view. Waiting for a file or the gateway doesn't count.
- **When it fails,** its panel says so, with **Try again**, and a command says so in a toast.
- **It's traced** like the rest: which extension, how long and what failed, never what it read.

### Drawing

Before anyone else's code draws:

1. **`View` survives a kind it doesn't know.** That part says "Update meh to see this", and the rest still shows.
2. **A panel is drawn again when what it read changed,** and not when the log grew. See [Hooks](#hooks).
3. **`View` gets** a table, Markdown, a switch and a choice. Colour stays meh's: a part can be good, failed or quiet, and
   never `#ff0000`.

### Hot reload

There are two, and they're the same machinery: put the new text in a new instance, and use it if it loads.

- **An update** needs no restart. The next click or panel gets the new one.
- **Writing one** happens in a thread. Ask an agent for one, it writes the folder and runs `meh extension try .`, and the
  app that has the thread open runs it beside that conversation, also when the agent is on another computer. Each save
  sends the new text over. One that doesn't load leaves the last one up, with the error and its line above it.

A tried extension sees that thread only, without asking, because the agent that wrote it had its files anyway. It gets no
hosts, no keys and no other threads. **Keep it** sends it to the gateway, asks for what it needs, and then every app has
it.

### Installing and updating

1. **Add extension** takes a Git address, or `acme/coverage` for GitHub. A branch, a tag or a folder in the repository can
   follow it.
2. The gateway gets that commit, with its own GitHub sign-in if it needs one. It runs nothing from it, and refuses links
   that leave the folder.
3. The person sees what it may do, and says yes. That commit is what's installed, and apps get it from the gateway.
4. **An update installs itself if it wants nothing new and can't `say` anything.** At worst it does what was already
   agreed to. Any other waits for a yes, and the old one keeps working. What you pushed from your own GitHub account
   doesn't wait.

**From a thread,** **Keep it** does the same without Git. To change it later, any thread can try a new one and keep that.

Nobody can stop a bad one for everybody. Turning it off does that for you, on every device at once.

In the shared settings it's `Op::Extension { id, from, pin, may }`, and one each for on, group, setting and gone. All
of them are `is_for_apps`, so an agent can write an extension but not install one.

### In settings

**Extensions** goes last, below Connectors.

- **The list** has each with an icon, a line about it and a switch. One that waits for you is on top. **Add extension** is
  where Add connector is on its page. From nine on there's a search, as everywhere.
- **Its page** has what it adds, what it may do, its settings and its group. The version and where it's from are at the
  bottom, small.
- **Ours are in the same list:** Changes, Pull request, Terminal, Files and Usage. Turned off, one is gone from every
  thread's panel. The overview and web pages aren't extensions, since the panel is nothing without them.
- **Connectors stay a page.** They're for agents, and extensions are for you.

Usage moves to TypeScript first, because it only reads and draws. If that comes out worse than the Rust, the API isn't
ready. Files, Changes and Pull request follow, one at a time. They come with the app, so nobody has to add them.
Terminal and Dev server stay in Rust. The panel shows both kinds side by side, mehd's and the app's.

Turning one off also turns off what opens it: a file in a conversation, a change, or Terminal's shortcut.

## The order

| | What | It's done when |
| --- | --- | --- |
| **1. The page** | On and off in the shared settings, the list and a page for each, and `View` that survives what it doesn't know | Turning off Terminal on one computer takes it out of the panel on another |
| **2. The engine, panels and commands** | `engine.wasm`, the `meh` module, `may`, a panel beside mehd's, commands, text in the composer, the six hooks, `meh extension try`, **Keep it**, and Usage in TypeScript | An agent writes the one above in a thread, and it redraws on save. Once kept, it's in every app |
| **3. From Git** | Adding by address, updates, requests through the gateway, and keys | Somebody else's extension is in every app, and a push to its repository updates it |
| **4. When something needs it** | Marks, shortcuts, another hook, and HTML pages after #11 | |

Step 1 alone is five switches that nobody needs, so 1 and 2 go out together.

## Try first

- **On a Mac.** The app is signed with the hardened runtime and no entitlements, and macOS may then refuse to run
  compiled WebAssembly. Either it gets an entitlement, or Macs use Pulley, Wasmtime's interpreter. That took 33 ms for a
  view that takes 0.8 ms compiled, so it would do.
- **On Windows and on ARM.** Only x86-64 Linux with glibc is measured.
- **Waiting.** `await thread.read()` has to give way to the rest of the app. The test only called straight through.
- **Errors.** That a mistake names the line in the `.ts` file, after the types are taken out.
- **Git on the gateway.** It passes on what workers ask of GitHub today, and may not have `git` itself.
- **Building it.** The engine needs the WASI SDK to compile QuickJS, which `./dev setup` and the release would have to
  get.

## To decide

**"Extensions" or "Plugins"?** Extensions, everywhere people look.

[The plugins page](../web/site/src/content/docs/docs/plugins.mdx) and the roadmap still say that one runs on the worker,
gives agents tools and steps in before a tool. They change once this is agreed.

## What was measured

On x86-64 Linux, with Wasmtime 51, QuickJS through rquickjs 0.15 and oxc 0.163, in optimized builds. The view had 200
rows, from 200 files as JSON.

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

An endless loop was stopped after the 100 ms it was given. One that kept taking memory stopped at 32 MB. The others kept
working after both. `fetch`, `require` and `process` don't exist in there.

## What others do

| | Code | Draws | Lesson |
| --- | --- | --- | --- |
| [**Orca**](https://github.com/stablyai/orca/blob/main/docs/reference/plugin-authoring.md) | A sandboxed page, or a Node worker with full access | Its own parts, or HTML | The closest to this. TypeScript without a build, and reload that keeps the last good one. Its workers run on the desktop too, but without a wall |
| [**Claude Code's mods**](https://code.claude.com/docs/en/plugins/mods/overview) | TypeScript inside Claude Code, as your user | Its own parts: panes, bands and rows | The same idea for one agent: hooks, commands and panes in one file, and Claude writes them for you. No wall, and no other agent or device |
| [**Zed**](https://zed.dev/docs/extensions/developing-extensions) | Rust in WebAssembly | Nothing yet | The wall works. No panels after years |
| [**Raycast**](https://www.raycast.com/blog/how-raycast-api-extensions-work) | Node, no sandbox | Native, from a tree | People can't tell an extension from the app. They review every one instead of a wall. We have the wall instead |
| [**Pi**](https://pi.dev/docs/latest/extensions) | In its own process, as your user | Its terminal | One file and a reload is why people write them |
| **VS Code** | Node, as your user | HTML and set places | [Extensions that turned bad in an update](https://socket.dev/blog/glassworm-sleeper-extensions-activated-on-open-vsx). It's why an update can't do more than was agreed to |
