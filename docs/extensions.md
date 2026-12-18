# Extensions

A proposal, from 17 December 2026. Nothing here is built. It replaces "Plugins" in [design.md](design.md#plugins), and
what people are told is on [the plugins page](../web/site/src/content/docs/docs/plugins.mdx). Numbers are
[measured](#what-was-measured), and what's still a guess is under [Try first](#try-first).

## The short answer

- **An extension is a folder** in the open [Agent Plugins](https://agent-plugins.org/specification) format, with our part in
  `tools.meh/`. Cursor, Codex and others can use the rest of it.
- **Its code is TypeScript, not Rust, and it runs inside WebAssembly,** in mehd on the thread's worker. No build step, and a
  save shows up in milliseconds. It can reach only what mehd hands it.
- **It draws with meh's own parts.** It returns a `View`, as our panels do today, and each client draws that.
- **People write their own, or add one from Git.** There's no catalog and nobody reviews them, so the wall and what a person
  agreed to are all there is.
- **The gateway owns everything shared:** what's installed, what each may do, its keys and its requests.
- **Settings > Extensions lists them,** ours and yours.
- **WebAssembly holds back code. It doesn't hold back words.** An extension that gives agents a tool or a skill can talk
  an agent into anything, and agents have no [sandbox](../web/site/src/content/docs/docs/sandbox.mdx) yet. So panels come first.

## What's there already

| | Today | What's in the way |
| --- | --- | --- |
| **Panels** | `Panel` in `mehd/src/panels.rs`: a name, an icon, a line for the overview, and `act`, which takes JSON and returns a `View` | `ALL` is a fixed array, and IDs and names are `&'static str` |
| **Drawing** | `View` in `meh-proto/src/ui.rs`, 15 kinds. The app draws them without knowing whose they are | A kind the app doesn't know fails the whole answer, and app and mehd can be different versions |
| **Refreshing** | The app asks again 2 seconds after a thread's log grows | Nothing says "this panel changed" when the log didn't |
| **Tools** | The MCP proxy gives each connector's tools to every agent, under the connector's name | Nothing. An extension can be one more `Source` |
| **Pages** | MCP apps run in a locked frame, in the conversation or the panel | On a Mac, [something may get out](https://github.com/dcramer/meh/issues/11) |
| **Sharing** | Connectors are in the shared settings, with groups, and only clients can change them | Nothing. Extensions work the same way |
| **iPhone** | No panel at all | An extension's panel won't show there until the phone has a place for one |

## The options

### Where its code runs

| | Wall | Start | Memory each | Adds to mehd | To write one |
| --- | --- | --- | --- | --- | --- |
| **TypeScript in WebAssembly** (this) | Yes | 0.2 ms | 0.6 MB | 7.5 MB | A `.ts` file |
| **Rust to WebAssembly,** as in Zed and our first design | Yes | Not measured | Not measured | 11 to 14 MB more than the runtime alone, since mehd needs a compiler | A Rust toolchain, and a build before each try |
| **TypeScript right in mehd,** in QuickJS | Only QuickJS itself, which is C. A bug in it is a bug in mehd, with every thread in it | 0.1 ms | 0.2 MB | 4.5 MB | A `.ts` file |
| **A Node process,** as in Pi, Raycast and Orca's workers | None. It's your user | 10 ms | 41 MB | Nothing, mehd installs Node | A `.ts` file and all of npm |
| **An MCP server with an app** | None if it's a command | The server's | The server's | Nothing | Any language, but it draws HTML |

Both of what we wanted from WebAssembly, fast and safe, survive having JavaScript inside it. What we give up is speed in
heavy work: QuickJS interprets, so an extension shouldn't parse 50 MB. If one has to, a compiler in mehd is the later step,
and it's the same wall.

One `engine.wasm` holds QuickJS. It's compiled once, when meh is built, so mehd loads it ready and has no compiler in
it. An extension is only text.

### How it draws

| | For | Against |
| --- | --- | --- |
| **`View`, drawn by each client** (this) | Looks like meh, works by keyboard and on a phone, and can't pretend to be a page | Only what `View` has |
| **HTML in a locked frame** (later, for what `View` can't do) | Anything. The frame exists | A browser view each, looks foreign, and waits for the Mac fix |
| **Code in the app** | The most freedom | Runs next to your keys, per client. No |

Raycast draws natively from a tree for the same reason. Orca offers both.

### What's in the box

**Agent Plugins 1.1,** published by Amazon, Cursor, Google, Microsoft, OpenAI and Vercel. It has fixed places for skills, MCP
servers and hooks, and each client gets a folder under a domain it owns. It says nothing about installing,
permissions or a sandbox, so those are ours. Claude Code has its own layout, which is close.

A format of our own would be simpler, but then nothing that exists would work in meh, and nothing written for meh anywhere
else.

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
├── skills/            optional, and any client's
├── mcp.json           optional, and any client's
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
      "may": { "read": ["coverage/**"], "ask": ["api.codecov.io"] },
      "settings": { "token": { "name": "Codecov token", "key_for": "api.codecov.io" } }
    }
  }
}
```

```ts
import { extension, ui, type Thread } from "meh";

export default extension({
  glance: async (thread: Thread) => ({ says: `${(await report(thread)).percent}%` }),
  panel: async (thread: Thread) =>
    ui.rows((await report(thread)).files.map((file) => ({ title: file.path, mono: true, detail: `${file.percent}%` }))),
});

const report = async (thread: Thread) => JSON.parse(await thread.read("coverage/summary.json"));
```

An extension is named after the repository it's from, `acme/coverage`, so nobody can use a name that isn't theirs. One
that was kept from a thread has only its own name.

### What it can add

| | Drawn or used by | When |
| --- | --- | --- |
| **A panel** and its line on the overview | The panel | First |
| **Settings** of its own | Its page in settings | First |
| **A connector,** from `mcp.json` | Connectors | With installing from Git. Addresses first |
| **A tool** for agents | The MCP proxy, under the extension's name | After panels |
| **A skill** | meh's MCP server, as in [#125](https://github.com/dcramer/meh/issues/125) | With #125 |
| **A page** in HTML | The locked frame | After #11 |
| **Stepping in** before an agent's tool runs | The agents' own hooks | After the sandbox |
| **A command** in `mcp.json` or `hooks.json` | The worker, as your user | After the sandbox |

Themes, editors, shortcuts and a panel outside a thread aren't here. Nobody has asked, and each is a promise to keep.

### What it may do

Nothing, until it says so in `may` and a person agrees. Agreeing is what installs it, and what they agreed to is what's
kept in the shared settings. mehd checks that copy and never the manifest, so an update can't help itself to more.

| `may` | People read | It gets |
| --- | --- | --- |
| `read: [globs]` | Read `coverage/` in a thread's folder | Those files and what's in those folders, never through a link that leaves the thread's |
| `changes` | See what a thread changed | The changed files and their diffs |
| `conversation` | Read your conversations | The thread's messages and steps |
| `usage` | See what threads use | Tokens and cost, for each turn and subthread |
| `pull_request` | See the pull request | What the gateway already knows of it |
| `change_pull_request` | Comment on, approve and merge pull requests | The same, done by the gateway. meh asks before each, in its own words |
| `ask: [hosts]` | Connect to api.codecov.io | A request, made by the gateway |
| `say` | Tell agents what to do | Messages to the thread, after somebody clicks |

`read` and `ask` together mean it can send those files there, so its page puts them in one sentence.

**No request leaves the worker.** The gateway makes them, as it does for GitHub: one `Source`, held in a `Kept`, so ten
threads ask once. It adds the key itself and the extension never sees it. It refuses addresses on this computer, the
local network and Tailscale, also after a redirect or a DNS answer. Without that, an extension could knock on every door the
gateway can reach. Requests only read at first.

### What WebAssembly doesn't hold back

An extension's code can't open a file, start a program or reach the network. But these go around it:

| | Why | So |
| --- | --- | --- |
| **A tool, a skill or `say`** | An agent reads it, and does what it says as your user | Its page says "Agents follow what it says". A new version waits for a yes |
| **A command** | It is a program, as your user | Not before the sandbox, and then inside it |
| **A panel that lies** | It can write "Signed out. Paste your key" | A panel always has the extension's name on it, and only settings take keys |

### Would ours work as extensions?

| | | What it needs |
| --- | --- | --- |
| **Usage** | Yes | `usage` |
| **Files** | Yes | `read`, for everything |
| **Changes** | Yes | `changes`, and `say` to ask for a pull request. Comments on a line would need more from `View` |
| **Pull request** | Yes | `pull_request`, `change_pull_request` and `say` |
| **Terminal** | Only the panel around it | `View::Terminal`. The shell is mehd's and the screen is the app's, both native |
| **Dev server** | Only the panel around it | `View::Page`. The browser is the app's, and the way to another device is the gateway's |
| **Speech to text** | No | A microphone, the composer and [an engine in C++](../web/site/src/content/docs/docs/speech.mdx) |

So meh has the heavy parts, such as a terminal, a browser and a diff, and an extension puts them together. An extension
that wants its own command in a terminal has to wait for the sandbox, since that's a program.

**Speech doesn't fit in three ways.** An extension runs on the thread's worker, and the microphone is where you are. The
model takes over a gigabyte in memory, and an extension gets 32 MB. The engine is native code that wants every core, and
QuickJS would never catch up. It stays part of the app. It can still have a line in Extensions, with a switch, so that nobody
gets half a gigabyte they didn't ask for. **Being on the list and running in WebAssembly are two things:** what's ours can be
native, and what isn't can't.

### What it can't do

- **Run where you are.** Nothing of it is in the app, so it has no shortcuts, no microphone and no say in the composer.
  The same file could run in the app one day, but then each client has to run it, iPhone too.
- **Answer before the worker does.** A click goes to the worker and back. That's fine for opening a file, and not for dragging or
  for a list that narrows as you type. Those have to be a part of `View`, which the app does by itself.
- **Look like nothing else in meh.** Until there are pages in HTML, it has only our parts.
- **Do things while nobody looks.** No timers, and nothing in the background. That comes with
  [schedules](../web/site/src/content/docs/docs/roadmap.mdx), if at all.
- **Use what needs Node.** Packages that are only JavaScript work, once they're copied in. What opens files, sockets or
  native code doesn't.
- **Work hard.** A view that takes 100 ms is stopped.

### Running

- **One instance for each thread that uses it.** It starts when asked and is dropped when the thread goes quiet. Starting costs
  so little that nothing has to stay warm.
- **Nothing is remembered in it.** `thread.keep` and `thread.kept` store JSON on the thread's worker, up to 1 MB.
- **Limits:** 32 MB, 100 ms of work for each call and 1 MB for each view. Waiting for a file or the gateway doesn't count.
- **When it fails,** its panel says so, with **Try again**. Other extensions and threads don't notice.
- **It's traced** like the rest: which extension, how long and what failed, never what it read.

### Drawing

Before anyone else's code draws:

1. **`View` survives a kind it doesn't know.** That part says "Update meh to see this", and the rest still shows.
2. **mehd says when a panel changed.** It's a new `News`, for a file the extension read, an answer it asked for, or a new version
   of itself. The app stops guessing from the log.
3. **`View` gets** a table, Markdown, a switch and a choice. Colour stays meh's: a part can be good, failed or quiet, and
   never `#ff0000`.

### Hot reload

There are two, and they're the same machinery: put the new text in a new instance, and use it if it loads.

- **An update** needs no restart, of mehd or of anything. The next time a panel is asked for, the new one answers.
- **Writing one** happens in a thread. Ask an agent for a panel, it writes the folder and runs `meh extension try .`, and the
  panel opens beside that conversation. Each save redraws it. One that doesn't load leaves the last one up, with the error and
  its line above it.

A tried extension runs in that thread only. It gets that thread's files and conversation without asking, because the agent
that wrote it had them anyway. It gets no hosts and no keys. **Keep it** sends it to the gateway, asks for what it needs, and
then every worker has it.

A tool's code reloads too, but its name and description don't, since a thread's list of tools can't change without
[losing the cache](terms.md#the-cache). New threads get the new one.

### Installing and updating

1. **Add extension** takes a Git address, or `acme/coverage` for GitHub. A branch, a tag or a folder in the repository can
   follow it.
2. The gateway gets that commit, with its own GitHub sign-in if it needs one. It runs nothing from it, and refuses links that
   leave the folder.
3. The person sees what it may do, and says yes. That commit is what's installed, and workers get it from the gateway.
4. **An update that no agent reads, and that wants nothing new, installs itself.** At worst it does what was already agreed to.
   One that wants more, or that agents listen to, waits, and the old one keeps working.

**From a thread,** **Keep it** does the same without Git. To change it later, any thread can try a new one and keep that.

Nobody can stop a bad one for everybody. Turning it off does that for you, on every worker at once.

In the shared settings it's `Op::Extension { id, from, pin, may }`, and one each for on, group, setting and gone. All
of them are `is_for_apps`, so an agent can write an extension but not install one.

### In settings

**Extensions** goes last, below Connectors.

- **The list** has each with an icon, a line about it and a switch. One that waits for you is on top. **Add extension** is
  where Add connector is on its page. From nine on there's a search, as everywhere.
- **Its page** has what it adds, what it may do, its settings and its group. The version and where it's from are at the
  bottom, small.
- **Ours are in the same list:** Changes, Pull request, Terminal, Files and Usage. Turned off, one is gone from every thread's
  panel. The overview and web pages aren't extensions, since the panel is nothing without them.
- **Connectors stay a page.** One that came with an extension says which, and goes with it.

Usage moves to TypeScript first, because it only reads and draws. If that comes out worse than the Rust, the API isn't
ready. Files, Changes and Pull request follow, one at a time. They still come with mehd, so nobody has to add them.
Terminal and Dev server stay in Rust, behind the same trait.

The app knows three of them by name: a file in a conversation opens Files, a change opens Changes, and a shortcut opens
Terminal. Turning one off has to turn that off too.

## The order

Each step is useful by itself.

| | What | It's done when |
| --- | --- | --- |
| **1. The page** | `Panel` with owned names, on and off in the shared settings, the list and a page for each, and `View` that survives what it doesn't know | Turning off Terminal on one computer takes it out of the panel on another |
| **2. The engine** | `engine.wasm`, the `meh` module, `may`, `meh extension try` and **Keep it**, `News` for panels, and Usage in TypeScript | An agent writes a panel in a thread, it redraws on save, and once kept it's in every thread |
| **3. From Git** | Adding by address, updates, requests through the gateway, and keys | Somebody else's panel is on every worker, and a push to its repository updates it |
| **4. For agents** | Tools through the proxy, and skills with #125 | One extension gives all three agents the same tool |
| **5. The rest** | HTML pages after #11. Stepping in and commands after the sandbox | |

Step 1 alone is five switches that nobody needs, so 1 and 2 go out together.

## Try first

- **On a Mac.** mehd is signed with the hardened runtime and no entitlements, and macOS may then refuse to run
  compiled WebAssembly. Either it gets an entitlement, or Macs use Pulley, Wasmtime's interpreter. That took 33 ms for a
  view that takes 0.8 ms compiled, so it would do for panels.
- **On ARM and with musl,** where releases run. Only x86-64 Linux with glibc is measured.
- **Waiting.** `await thread.read()` has to give way to other work inside mehd. The test only called straight through.
- **Errors.** That a mistake names the line in the `.ts` file, after the types are taken out.
- **Git on the gateway.** It passes on what workers ask of GitHub today, and may not have `git` itself.
- **Building it.** The engine needs the WASI SDK to compile QuickJS, which `./dev setup` and the release would have to get.

## To decide

1. **Do updates that agents listen to wait for a yes?** Yes, until there's a sandbox. Except from your own GitHub account, since
   you pushed it.
2. **"Extensions" or "Plugins"?** Extensions, everywhere people look. The page and the roadmap change with it.

## What was measured

On x86-64 Linux, with Wasmtime 51, QuickJS through rquickjs 0.15 and oxc 0.163, in optimized builds. The view had 200 rows,
from 200 files as JSON.

| | Compiled | Pulley | QuickJS without WebAssembly |
| --- | --- | --- | --- |
| **Start one** | 0.2 ms | 5 ms | 0.1 ms, with its code |
| **Draw** | 0.8 ms | 33 ms | 0.4 ms |
| **Replace one, and draw** | 1 to 2 ms | 37 ms | |
| **Memory each,** with 20 of them | 0.6 MB | 0.6 MB | 0.2 MB |

| Adds to mehd | |
| --- | --- |
| Wasmtime, without its compiler | 1.0 MB |
| The engine, compiled | 3.4 MB, 1.4 MB when zipped |
| oxc, to take the types out | 3.2 MB. It takes about 0.1 ms for a small file |

The mehd installed on the computer that measured it is 96 MB.

An endless loop was stopped after the 100 ms it was given. One that kept taking memory stopped at 32 MB. The others kept
working after both. `fetch`, `require` and `process` don't exist in there.

## What others do

| | Code | Draws | Lesson |
| --- | --- | --- | --- |
| [**Orca**](https://github.com/stablyai/orca/blob/main/docs/reference/plugin-authoring.md) | A sandboxed page, or a Node worker with full access | Its own parts, or HTML | The closest to this. TypeScript without a build, and reload that keeps the last good one. But its workers run on the desktop, not where the agent is |
| [**Zed**](https://zed.dev/docs/extensions/developing-extensions) | Rust in WebAssembly | Nothing yet | The wall works. No panels after years |
| [**Raycast**](https://www.raycast.com/blog/how-raycast-api-extensions-work) | Node, no sandbox | Native, from a tree | People can't tell an extension from the app. They review every one instead of a wall. We have the wall instead |
| [**Pi**](https://pi.dev/docs/latest/extensions) | In its own process, as your user | Its terminal | One file and a reload is why people write them |
| **VS Code** | Node, as your user | HTML and set places | [Extensions that turned bad in an update](https://socket.dev/blog/glassworm-sleeper-extensions-activated-on-open-vsx). It's why an update can't do more than was agreed to |
