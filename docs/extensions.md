# Extensions

The design of the whole system, from 18 December 2026. It replaces "an extension adds to the desktop app", which a browser
or a phone's simulator doesn't fit: an agent uses it on one device, and you look from another.
**[What's built](#whats-built) is less than this.** Everything else is a plan, and [the order](#the-order) says what comes first.

| | |
| --- | --- |
| **This page** | What an extension is, where it goes, how it gets there and what can go wrong |
| [extension-views.md](extension-views.md) | Views: the engine, drawing, hooks and scopes |
| [extension-programs.md](extension-programs.md) | Programs: tools, live screens, and what the browser and both phones need |
| [The spec for authors](../web/site/src/content/docs/docs/extension-spec.mdx) | Every field, call and limit, as built |

## What it's for

- **Agents get a browser, an iPhone and an Android phone,** and you watch or take over from whatever you have with you.
- **You choose what's added,** once. Until something uses it, it takes no memory, no CPU and next to no disk.
- **Panels and pages of your own,** such as a map of a project's threads. An agent writes one, or you add one from Git.
- **meh knows nothing of phones or browsers.** A fourth kind of screen needs no change to it.

## In short

**You add an extension to your meh, not to an app or a device.** It has two parts, and may have just one:

| | What it is | Where it runs | Such as |
| --- | --- | --- | --- |
| **View** | What you see: a panel beside a thread, or a page for a project | In the app you're looking at, behind a wall | Changes, Files, [a map of threads](#a-page-for-a-project) |
| **Program** | What gives agents tools, and can have a live screen | On each of your devices where it works, as you | Browser, iOS Simulator, Android Emulator |

**A session** is one thread using a program, such as its iPhone 17 Pro. Every app can list, show and close it.

Five rules hold everywhere:

1. **It adds, and never changes what's there.** Not another's tools, not a message, not how an agent runs.
2. **Everything it adds has its name on it,** so meh can find it and take it away. Removed, it leaves nothing.
3. **It says what it needs, and meh does it.** It never learns what other devices there are.
4. **The gateway runs none of its code.** It keeps what's added, and lets devices in.
5. **A program runs on the device of the thread that uses it.** So the code, the builds and `localhost` are right there. For the iOS
   simulator, the agent runs on the Mac, and you look from Windows or your phone.

## Who decides what

| | Decides | Keeps |
| --- | --- | --- |
| **You,** in the desktop app | What's added. That's the only decision, and it covers [all it may do](#what-you-agree-to) | |
| **Gateway** | What's sent to which device | What's added, its files, and the list of sessions |
| **The thread's worker** | Whether a program is ready there, has room and may run. It starts, stops and cleans up | The program, its cache, each session's files, and the settings it last heard, so it can start without the gateway |
| **Apps** | What's drawn | Views, as something they can fetch again |
| **Program** | Whether it can run here, and how it starts, ends and cleans up | Nothing that meh doesn't know of |

A phone can look at a session, use it and close it. Adding and removing is for the desktop app.

## Where it runs

### You approve it once

**Adding an extension is the only decision.** You see what it may do, you say yes, and it's on every device where it works. There's
nothing to choose for each device, and one that you add next year gets it by itself.

- **Nothing large comes with it.** A device gets a few KB, and looks if it could run it. A phone starts, or a tool is downloaded, when a
  thread first uses it.
- **A device it can't work on is left alone.** The iOS simulator needs a Mac, and that a device is a Mac is something meh knows.
- **One that lacks something** says so in Settings, with [Set up](#set-up). Nothing nags you about it.
- **A device that runs no threads** gets no programs either.
- **It's on work and personal devices alike.** What it's used for is
  [kept apart](../web/site/src/content/docs/docs/profiles.mdx#keeping-work-and-personal-apart) with the threads that use it.

If somebody wants one on fewer devices, tags can limit it later, in a change of its own. Until then it would only be one more
question to answer.

### Two things have to be true

A thread gets a program's tools where both hold. Its worker checks them, and again before it starts one:

| | Who knows | If not, people read |
| --- | --- | --- |
| **It could ever work:** `needs` | The device | Needs a Mac |
| **It works now** | The [check](#the-check), run on that device | Needs Android's SDK |

### A thread that needs a Mac runs on the Mac

There, an agent has the code, Xcode and the phone together. It builds, taps and reads logs with its usual tools, and nothing is copied
back and forth. You start it from any app and watch the phone from there.

| | How |
| --- | --- |
| **You start one** | Pick the Mac, as for any thread |
| **An agent on Linux needs one** | It starts a subthread on that tag. That one begins from its last commit, and its own commits come back, both without a push |
| **A thread is already somewhere else** | A subthread, too. Later, [moving a thread](../web/site/src/content/docs/docs/placement.mdx#moving-a-thread) |
| **The Mac is off** | `device_list` says so, as for any device |
| **The project isn't there** | The Mac needs a checkout, or a remote to clone it from, as for any thread |

**An agent finds it by the tag.** Without the simulator on its own device it has none of its tools, but `device_list` shows which
device has it.

### Tags it gives

A device where the check succeeded gets `ios-simulator:ready`, always with the extension's name in front. A program can add up to 8
more, which it has to list in its manifest. They're for you and your agents, to start a thread there. They go when the extension
does, or when the check stops succeeding.

### Windows

`mehd` runs in WSL and never on Windows itself, so a "Windows desktop" is Linux to a program:

| | In WSL |
| --- | --- |
| **Browser** | Works with a Chrome that's in WSL. Not with the one on Windows |
| **iOS Simulator** | Never. The thread runs on a Mac |
| **Android Emulator** | Only with an SDK in WSL and Windows' nested virtualization. Nobody has tried. Otherwise the thread runs elsewhere |

The app on Windows shows any of them, wherever the thread is.

## How it gets there

It's how [skills](../web/site/src/content/docs/docs/skills.mdx) reach devices already, with a check at the end:

```
app, thread or Git  →  gateway  →  each device it fits  →  check  →  ready
   files and line        kept by hash     fetches what it lacks
                            ↓
                      each desktop app, for its view
```

### The package

**A package is text files, known by their hash.** 256 KB at most, up from 64, since it's no longer in the settings. 8 MB for all of them
together, since a gateway that moves sends its whole database in one piece, and that can be 48 MB.

- **The settings hold only a line for each:** its name, the hash, the manifest and where it's from: a release of meh, a thread of yours, or
  a Git address with its branch, folder and commit. Whether it's on is a change of
  its own. Otherwise an update that installs itself could undo what you just switched off.
- **The files are in the gateway's database,** once for each hash. There they're saved, backed up and [moved to another
  gateway](../web/site/src/content/docs/docs/moving.mdx) with everything else. A folder beside it would be left behind, and one
  that you wrote in a thread can't be fetched from anywhere again.
- **A device fetches a hash it lacks,** if it could run it, and refuses files that don't have it. Desktop apps fetch all of them, to draw
  views and to show a program's command.
- **The hash is today's,** `Package::mark`, over every file and the manifest.
- **You agree to a hash.** The app sends it with the files, in one request, and the gateway refuses if they don't fit together. It takes the
  manifest from the files itself, so what's in the settings is always what's in the package.
- **The gateway has only the newest files.** A device that still runs an older version has those itself.

**[Built](architecture.md#which-extensions-you-have-and-could-add):** the lines, the files by hash in the gateway's database, and that
an app fetches each once. A worker still gets every file within its settings, on every change of any setting, and 64 KB is the most.

### Larger things

**A program fetches what it needs by itself,** when it's first used, and keeps it in `MEH_CACHE`. All threads on that device share that
folder, and it goes with the extension. The simulator gets 14 MB of idb that way, from its maker, and checks it against a hash in its own
code. While it does, it says so: "Getting idb, 14 MB".

`npx` and `uvx` need an exact version. What those fetch isn't covered by a hash.

**What has terms to accept is never fetched,** such as Android's SDK. That's [Set up](#set-up).

### The check

**An ordinary program is ready where `needs` fits.** Nothing starts, so nothing is downloaded on a device that may never use it. One that
needs more, such as a Chrome or an SDK, says `"checks": true`. Then meh starts it for a moment, and it answers for itself:

| It says | meh |
| --- | --- |
| `{"ready": true, "tags": ["…"]}` | Gives the tags. Threads can use it |
| `{"missing": "Android's SDK", "setup": "Install …"}` | Shows "Needs Android's SDK" and **Set up** |
| Nothing within 60 seconds, or it ends | Shows "Couldn't start", with the reason |

- **When:** it arrived, changed, `mehd` started, a session couldn't start, or somebody clicked **Check again**. Never on a timer.
- **It gets no thread, code or sign-in,** and mustn't start or fetch anything large. Browser looks for a Chrome, and leaves Playwright
  alone.
- **It isn't asked for its tools.** That happens once for each version, as today, when the first agent starts on that device.

### Set up

**Set up starts a chat on that device,** with the agent any new one there would have, what the program said is missing and how to get it. An
agent does it, asks you for a licence or a password, and deals with whatever is odd about that computer. When its turn ends, meh checks
again. So no extension brings an installer, and nothing large comes without somebody seeing it.

What `setup` says is written by the author and read by an agent there. That gives an author nothing new: the program runs there as
you already.

### Each device says how it's going

In its `WorkerInfo`, for each extension: which hash it has, and one of these.

| State | People read |
| --- | --- |
| Fetching | Getting it |
| Checking | Checking |
| Ready | Ready |
| Missing | Needs Android's SDK. **Set up** |
| Failed | Couldn't start. The reason, and **Check again** |
| Too old | Has to update first |

A device that's away shows what it last said, and "Offline". It catches up when it's back, from the settings alone, so nothing is
queued for it.

**It saves the settings it last heard,** all of them, since a thread's tools also depend on its project. It goes by those until it hears
new ones. **It deletes only what it was told is gone,** never
what's merely missing. Today a device waits until it has heard, and still can't tell the two apart after that.

### A new version

| | What happens |
| --- | --- |
| **From meh,** and wants nothing more | The first app that has it gives it to the gateway. It installs itself, as today |
| **From meh, and wants more** | It waits, and the old one carries on. The dialog marks what's new |
| **You changed your own** | **Keep it** replaces it |
| **From somebody else** | It waits if it has a program or can send, since that can be different with the same words. One that only looks installs itself |

**"More" is one more row** in the list of [permissions](#what-you-agree-to), and nothing else.

**That's also for one from meh with another command,** such as a newer Playwright. It's from whoever made the app, which runs as you already.

**A device has one version.** The new one is checked when it comes, and if it can't run there, the device's page says why.

**A session that's on stays on its version.** Otherwise a phone would go away in the middle of a test. Its files stay until then. One that's
asleep wakes on the new one.

**Removing isn't like that:** sessions end at once, on every device that can be reached.

**Off** ends its sessions and takes its tools away, and keeps its files. A switch in the list, as for Changes and Files today.

### Turned off, removed, or a device leaves

| | At once | When it's back, if it was away |
| --- | --- | --- |
| **Removed** | Workers refuse every call, end its sessions, let the program [erase](#it-ends-by-itself) what it made, and delete the rest | The same. The old files are still there, so the program can still do that |
| **A device is removed or suspended** | It's cut off, with its threads | A removed one hears nothing. What runs there ends by itself, [when nobody uses it](#it-ends-by-itself) |
| **A device is offline** | Its threads carry on, as they do without a gateway | It learns that it was removed |

## A session

**One for each thread and extension.** Several pages or phones are in the same session, and a subthread has its
own. It has the version, whether it's on, and what's open: for each its title, icon, a line about it, and its buttons.

| State | |
| --- | --- |
| **Starting** | With what takes so long, such as "Getting idb, 14 MB" |
| **On** | |
| **Asleep** | It ended by itself. Its files are there, and the next call starts it again |
| **Failed** | With the reason, until the next call |

### Where it's known

- **The thread's worker owns it,** and tells the gateway when something changes. Saved there, so it's right after a restart.
- **The gateway has them all** in its index, so every client gets them with everything else: desktop, iPhone or a script. A client that
  can't draw a phone can still say that one is running, and close it.
- **It needs no gateway.** The worker knows when its thread is archived or the session closed, and does the rest by itself.

### It starts when it's used

An agent has the tools from its start, by name. The first call starts the program.

**Tools are there if the thread's device is ready for them.** Turning an extension on or off changes them the next time an agent starts,
which keeps [its cache](terms.md#the-cache). A call to one that's gone is refused, and says why.

They cost little: agents load names, and a tool's definition when they need it. The browser's 25 tools are about 5,700 tokens and the
simulator's 8 about 740. Only GPT-5.5 on a ChatGPT plan gets all of that in each thread. So there's no switch for each project.

### It ends by itself

| When | What stays |
| --- | --- |
| **10 minutes without a call,** and nobody looking | Its files, such as a browser's sign-ins |
| **Somebody closes it,** in its panel's menu | Nothing. It's also how to start afresh. A call that's running ends, and says so. Putting a panel away isn't closing |
| **The device has no room,** and it's the one used longest ago | Its files |
| **The thread is archived or deleted** | Nothing. What it left elsewhere is erased |
| **`mehd` restarts,** also after a crash | Its files. What was on is ended first, and starts again with the next call |

**Ending is asked for first.** The program hears `{"do": "end"}` and has 30 seconds, since an emulator that's killed can damage its
disk. If it ends by itself with nothing wrong, it's asleep too.

**Every process of a session has its mark,** `MEH_SESSION_ID`, and not the thread's, since archiving gives what has the thread's 5
seconds. `mehd` ends what has a session's mark when it stops, and as it starts, in case it crashed. What they take counts for the thread.

**For good is something else.** A phone is 2.7 GB in Xcode's own list, outside any folder of meh's, and by the time its thread is archived
it has usually been asleep for hours. So meh starts the program once more [to erase](#what-it-says-of-itself), and gives it a minute. Only
then do its files go. If that fails, meh tries again when `mehd` next starts, and the device's page says what's left, with **Forget it**
for what will never go.

**An update of `mehd` waits** for a turn, as today, and so for a call. A page that's only open doesn't hold it up.

### Room

**The manifest says what one takes:** `"memory": 2500`, in MB, and 250 if it says nothing. A session starts if the device has that much free.
So your own simulators count too, and whatever else is running.

- **One that has just started hasn't taken its share yet,** so meh keeps the rest of it free.
- **They start one after the other,** so two never count on the same memory.
- **If it doesn't fit,** the one that nobody has used for longest goes to sleep first, but never one that somebody looks at or that's in the
  middle of a call. If that's not enough, the tool says who has the room: "No room for another phone. Two threads use one".

**The disk is for the program to check.** Only it knows that a phone needs 10 GB.

### A call

It's the same as a call to a connector today. meh sets no limit, and the program hears it when the agent stops one.

**meh never repeats one.** If the program ends in the middle, nobody knows if that tap happened. The tool says exactly that, and to look at
the screen first.

## Watching from elsewhere

An app asks the gateway for a session's screen, and the gateway asks the thread's worker. It's as
[built](extension-programs.md#live-screens): the next picture once the last has arrived, so a slow connection gets fewer and never older
ones. When nobody looks, none is made.

**Pictures get a route of their own,** as plain bytes. A worker's reports also carry its sign of life, and the gateway gives it up after 45
seconds without one. Two pictures may be on their way at once if one at a time feels slow, which [has to be tried](#the-order).

## Looking at it

| | Desktop | iPhone | Script |
| --- | --- | --- | --- |
| **Sessions** | Each open thing is a panel, with its own title and icon | In the thread, by the same titles | In the index |
| **A live screen** | Look, click, type, paste | Look, tap, type | Pictures and input over the API |
| **Buttons** | Beside the screen | The same | By name |
| **A view's panel or page** | Yes | Next, once we know that Apple allows it | No |
| **Adding and removing** | Yes | No | Yes, with an app's or script's key |

- **Buttons are data:** an id, an icon and a name, such as Home. An app draws them, so they're the same everywhere.
- **The iPhone shows a screen in a page of meh's own,** since both apps have a web view. It isn't an extension's code.
- **An extension's view should be on the iPhone too,** since [a map](#a-page-for-a-project) is most useful there. The engine could run
  there without compiling, as on Macs. But [Apple's rule 2.5.2](https://developer.apple.com/app-store/review/guidelines/#software-requirements)
  forbids downloading code that changes what an app does. A view only gives data to draw, and the rule doesn't say if that's enough. So we
  ask Apple before building it. If the answer is no, one of your devices runs the view and the phone gets what to draw. That needs a
  device that's on.
- **A program and a view of the same extension can't talk.** None of ours needs it. It would need a promise about versions, since they
  can differ for a while.

## A page for a project

A panel is beside one thread. Some things are about all of them, such as a map: each thread is a box below the one that started it, with
how far it is, and what it waits for. You see at a glance what's going on in a project, and open or start one from there.

**That's a view with another place,** and no new kind of extension:

```json
"page": { "name": "Map", "icon": "network" },
"may": ["see", "say"]
```

```ts
page: async (project) => ui.graph((await project.threads()).map((thread) => ({
  id: thread.id, below: thread.parent, title: thread.title, state: thread.state,
  detail: thread.progress && `${thread.progress.done}/${thread.progress.of}`,
  open: thread, buttons: [{ icon: "plus", name: "Start one below", does: { start: { below: thread.id } } }],
})))
```

| It needs | Now | |
| --- | --- | --- |
| **A place** | Only beside a thread | A page opens from its project in the sidebar, where a conversation would be |
| **The threads** | The app has them, but no view may ask | `see`. It's drawn again when one of them changes, like all that a view has read. Nothing is polled |
| **To start one below another** | `start` makes one beside this thread | `below` says whose it is |
| **How far each is** | Only the step it's at | `progress` in a thread's summary, counted by its worker from the plan |
| **A graph** | Rows, but no boxes and lines | `ui.graph`. The view says what's below what, and meh places, draws, moves and zooms it, the same in both apps |
| **Filters** | Here | Buttons above it, and a search |

- **Colour is a state, not a choice:** running, done, waits for you, failed or quiet. So a map reads like the sidebar.
- **500 boxes at most.** Archived threads aren't in it unless it asks for them.
- **What isn't a thread yet** is a thread that an agent suggested. Those are only in a conversation's log today. A thread's summary has to
  say which are open, and then a click starts one.
- **What meh doesn't know,** such as decisions made or risks found, has to come from the agent. An extension already keeps a note of 1 KB
  on each thread, after a click. Letting an extension's tool write that note would do it. That's for when a map needs it.

## What you agree to

**There are three permissions.** meh writes the words, and an author can only ask for one of these. A manifest that asks for something
else isn't installed.

| People read | It gets | Asked for with | Who checks |
| --- | --- | --- | --- |
| **See your threads and code** | A project's threads and how they're doing, and the files in their worktrees. Not what was said | `see` | The app |
| **Send messages and start threads** | That, right after a click | `say` | The app |
| **Run on your devices** | All you can do there. For one that isn't meh's, the dialog says so, with the exact command | A program | You |

| | See | Send | Run |
| --- | --- | --- | --- |
| **Browser, iOS Simulator, Android Emulator** | | | Yes |
| **Map, Changes** | Yes | Yes | |
| **Files** | Yes | | |

**One row is one thing to decide, and only if saying no to it would keep something from the extension.** That's why these aren't rows:

- **What a program does.** It runs as you, so it can read your code, reach `localhost`, run commands and download files anyway. Rows for
  those would look like limits, and hold nothing back. It still says in its manifest what it wants from meh, such as `needs` and `memory`, because
  meh has to do that for it. When there's a [sandbox](../web/site/src/content/docs/docs/sandbox.mdx) that can
  hold it back, they may become rows.
- **Changes, some files, all files, or the list of threads.** Nobody would agree to one of them and not to the others. A view can't
  send what it sees anywhere but to an agent, and that's the second row.
- **How large a download is.** That's shown while it's fetched, and before **Set up** starts a large one.

**No view reaches GitHub, or another service you signed in to.** That would be one more permission for each, and
[no extension needs one yet](extension-views.md#other-services).

What a view gets for each is under [Scopes](extension-views.md#scopes), with [what none of them
gives](extension-views.md#what-no-scope-gives).

- **All or nothing.** You approve the list, not each row.
- **From Git it's the same,** also with a program.
- **An update that wants one more row waits,** and shows only that. So does each update of somebody else's program, since it's other code
  that can do all you can.
- **You can read it again** under **Permissions…**, any time.

**One you're trying** in a thread runs only on that thread's device, [after you agreed](extension-programs.md#a-program-youre-trying).
To try one for a Mac, start the thread there.

### Who could do what

| | Could | Held back by |
| --- | --- | --- |
| **A bad program** | Everything you can, on each of your devices that can run it, for work or not | You, before you approve one that isn't meh's. Each update of it waits for you. A [sandbox](../web/site/src/content/docs/docs/sandbox.mdx) later |
| **A bad view** | What its scopes give. With `say`, one click can tell an agent anything, also something else than the button says | The wall, and what you agreed to. One message for each click, and you see it in the conversation |
| **A device that was taken over** | What it can today: whatever its own threads can | It can't add an extension |
| **A device that says it's ready** | Be given threads that need a phone | Groups. The same is true of any tag today |
| **An agent that was tricked** by a page | All it can anyway: it has a shell as you, and can start threads on your other devices | It can't add, remove or agree. The page's words reach it as those of any website do |
| **A lost phone** | Use sessions, also a browser you're signed in with | It can write to agents already. Remove it, and it's out |
| **Another user of the device** | Reach the browser's port while it's on. That's more than the browser: it can open files as you | Nothing yet. Playwright's server can't use a pipe. The emulator can ask for a token, with `-grpc-use-token`, and ours has to |

The audit log has each time one is added, changed, removed or set up.

## What it says of itself

```json
{
  "$schema": "https://agent-plugins.org/schemas/1.1.0/plugin.schema.json",
  "name": "ios-simulator",
  "description": "Agents run and tap through iPhone apps",
  "extensions": {
    "tools.meh": {
      "api": 2,
      "program": {
        "name": "iOS Simulator",
        "icon": "smartphone",
        "needs": "mac",
        "checks": true,
        "memory": 2500
      }
    }
  }
}
```

The command is in `mcp.json`, as for any client. A manifest with a field that this meh doesn't know isn't installed, so nobody agrees
to half of it. `api` says which meh it's for.

**Why it was started is known from the start,** in `MEH_FOR`, so a program never has to wait and see:

| `MEH_FOR` | It has to |
| --- | --- |
| `run` | Serve a session |
| `check` | Say if it could, and end |
| `erase` | Undo what's outside its folders, and end |

meh and the program talk over MCP, and over the socket in `MEH_SESSION`, a line of JSON each:

| From the program | | From meh | |
| --- | --- | --- | --- |
| `{"ready": true, "tags": […]}`, `{"missing": …}` | In a check | `{"do": "end"}` | End within 30 seconds |
| `{"says": "Starting iOS"}` | While it starts | `{"do": "watch"}`, `next`, `unwatch` | For a screen |
| `{"open": […]}` | What's open, with titles, icons and buttons | `{"do": "press", …}` | A button |
| `{"screen": …, "picture": …}` | | Clicks, keys, text | For a screen |

All of it is optional. An ordinary MCP server knows none of it, and works.

`PLUGIN_ROOT` has its files, `PLUGIN_DATA` is this session's folder, and `MEH_CACHE` is shared by the device's threads. It starts in the
thread's worktree.

## In settings

**The list** has each extension, a line about it, and **Add** or a menu. Below one with a program are its devices, but only those that
need something: "maximus needs Android's SDK". When all is well there's nothing.

**Its page** has its permissions, each device it could run on with its state, and in small letters at the bottom the version and where
it's from.

**Add** opens the dialog with its permissions, and nothing else to fill in. Where nothing could ever run it, there's no **Add**: "Needs
a Mac". Where a device could but isn't ready, you can still add it. That's how you get to **Set up**.

**A device's page** has what runs there now, with **Close**, and what it takes in memory and on disk.

Nothing here counts, and nothing asks for you: a device without an SDK isn't a problem to solve.

## When something goes wrong

| What | What people or agents read | Then |
| --- | --- | --- |
| **Its device isn't ready** | Agents there have no such tools. `device_list` shows which device has it | It starts a subthread there, or goes on without |
| **The device goes offline** | Offline, as its thread does. The last picture stays, marked as old | The agent carries on there. The screen is back when the device is |
| **The gateway is away** | Nothing for the agent. You can't look | It works again by itself |
| **The program crashes** | What it said last | The next call starts it. Never in a loop, since only a call starts one |
| **It hangs** | The call goes on until the agent or you stop it | **Close** ends it, asked or not |
| **The disk is full** | It couldn't start, and why | |
| **It can't fetch what it needs** | From where, and why | The next call tries again |
| **Two versions at once** | Nothing. A session keeps its own | |
| **The gateway moves** | Nothing. Files are in its database, and workers say again what they run | |
| **A thread is restored** after it was archived | Nothing. Its session is gone, and the next call starts anew | |
| **The device's `mehd` is too old** | Has to update first. Agents there have no such tools | It updates by itself |

## Old and new versions together

- **The new lines are beside the old packages,** which stay in the settings exactly as they are. An older app or worker goes on with those, and
  a new one uses them only where there's no line yet. So nobody is sent something they can't run. An old worker deletes the files of what's
  missing, and with them what a browser is signed in to, so taking the packages away early would do harm.
- **The gateway makes a line** for each package that has none, with the same id and hash. You agreed to exactly that already.
- **Turning off, removing, notes and choices** go by the id, so they hold for both.
- **The packages go** once every worker says it knows the lines, with a number in its `WorkerInfo`. An app that's still older finds no
  extensions then, until it updates.
- **An older app can't change one.** It's told "Update meh first".
- **What was removed stays removed:** a worker compares when, as it does for notes. One that was added again isn't gone.
- **A worker's data:** a step for the settings it last heard, and one for sessions.
- **`api: 1`** still works for views. Ours with a program move to 2, and nobody else has one.

## What's built

The engine and views, trying and keeping one, scopes, programs that bring tools, live screens, and
[what the gateway keeps and offers](architecture.md#which-extensions-you-have-and-could-add). Browser is one of those, and so is an iOS
simulator, with `needs` and tags. Each has its own buttons above the picture.
[extension-views.md](extension-views.md#whats-built) says where each is.

| From here | Becomes |
| --- | --- |
| A worker gets the files within its settings, 64 KB for each at most | It fetches a hash it lacks |
| `needs` and `tags` beside `may`, and `screens` with a name and an icon | In `program`. `ready` comes by itself |
| `changes` and `read` in `may`, and up to five rows to agree to | `see`, and [three rows](#what-you-agree-to). One that has the old names keeps what it had, and its first update with `see` waits for a yes |
| `MEH_CHECK`, `MEH_CLEAN_UP` and files named `tags` and `clean-up` | `MEH_FOR`, with the answers over the socket |
| `MEH_SCREEN` | `MEH_SESSION`, with more in it |
| Pictures among a worker's reports | A route of their own |
| The simulator counts what runs, and ends old ones | meh does |

## The order

Each is whole, and what comes after doesn't change what it stored or sent. So the first one already has the whole manifest, where an
extension is from, also a Git address, and all of `MEH_FOR`.

| | What | Done when |
| --- | --- | --- |
| **1. Files and places** | Workers fetch packages by hash, the check, each device's state, remembering the settings, moving old data | An extension added on Windows is ready on two Macs. One that was off gets it when it's back. After the gateway moved, all of it is still there. A restart without the gateway deletes nothing |
| **2. Sessions** | The list, closing, sleep, room, `end` and `erase`. Browser and the simulator use them | A phone that nobody uses is gone after 10 minutes, `kill -9` of `mehd` leaves none behind, and a script can close one |
| **3. iPhone** | Live screens and buttons, with a route for pictures that workers send to. It carries the size beside the bytes | You sign in to a page from your phone, for an agent |
| **4. Android,** and **Set up** | The emulator | From nothing to a phone, with one licence to accept |
| **5. From Git** | Adding by address, with a program too. GitHub first, as for skills | A push updates a view that only looks, in every app. Any other waits for a yes |

**[The map](#a-page-for-a-project) can be built beside any of these:** first the list of threads, pages and the graph on the desktop, then
on the iPhone. That one is done when somebody finds the thread that waits for them from their phone.

**Before `see` replaces `read` and `changes`,** a link has to show its whole address and ask. Today it opens at once, and could carry your
code away.

**Try first,** since each could change the design, and none needs any of it built:

| | Before |
| --- | --- |
| **A thread on a Mac that's left alone:** does it fall asleep in the middle? Nothing in `mehd` keeps one awake today. While a turn runs, it should | 2 |
| **A live screen** through a gateway over a slow link | 3 |
| **An Android emulator:** how large and slow its pictures are, if a copy with `-read-only` is enough, and how long it takes to end | 4 |
| **A signed Mac app** that runs a view. It hasn't been seen since [Macs use the slower engine](extension-views.md#try-first) | 5 |

**Tests:** a pretend program with a screen, in the bench that runs several devices. Each row under [When something goes
wrong](#when-something-goes-wrong) is one.

## Not in it

| | Why |
| --- | --- |
| **Extensions that run on the gateway** | Only something that acts while no thread runs needs that, such as a schedule. None of these do |
| **A sign-in that several threads' browsers share** | Each thread has its own. It's worth having, and needs a decision about who may use it |
| **Real phones** | An extension could. Two threads would want the same one, and nothing locks it yet |
| **A switch for each project** | It would save few tokens now, and be one more thing to set |

## Thought about, and not chosen

| | |
| --- | --- |
| **Building the three into meh,** and extensions only for views | Less to build. But sessions, room and screens are needed anyway, and nobody could add a fourth, such as a test board on a Raspberry Pi |
| **Picking the devices or tags** when you add one | You approve an extension, and what it may do. Where it works is for meh to find out |
| **A program on another device than its thread,** such as an agent on Linux with a phone on a Mac | It was the plan for a day. The code has to be copied over before each build, with a shell there to build it and a tunnel back for `localhost`, and each lets one device further into another. In the end the agent works on the Mac anyway, only from afar |
| **Driving a browser on your own desktop** | It stops when you close the app, and your phone can't see it |
| **One program for each device,** shared by its threads | A crash takes everybody's, and an ordinary MCP server couldn't be used |
| **The gateway pushes files to devices** | As it does with builds of meh, which are large and have an order. These are small, and a device knows best what it lacks |
| **Devices fetch from Git themselves** | Each would need your sign-in, and one you wrote in a thread isn't on Git |
