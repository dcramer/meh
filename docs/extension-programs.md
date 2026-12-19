# Programs

What gives agents tools, and can have a live screen. [extensions.md](extensions.md) is the design of the whole: where a program runs, how
it gets there, and sessions. This is about what's in one, and what the browser and both phones need.

**Built:** tools, live screens and the browser, for a thread on the same device. The iOS simulator is written, and being tried on a Mac.
Where this page and the design differ, such as `MEH_SCREEN` and `MEH_SESSION`, this one says what's there now, and
[the design](extensions.md#whats-built) what it becomes.

## Tools for agents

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
- **An update from somebody else always waits for you,** since the program can be different with the same command.
- **`npx` and `uvx` need an exact version.** Otherwise a new one would run that nobody agreed to. What that package
  itself needs can still change.
- **No address of a service.** Those go under Connectors, where you add them yourself. An extension could otherwise send
  what your agents say to its author.

### A program you're trying

An agent wrote it a minute ago and nobody has read it, so nothing of it runs before you agree. The strip above the panel
says "Let it run its program?", and **Let it** opens the same dialog as **Keep it**: the permissions, the exact command and
the line about trust.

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

## Live screens

Three extensions that ours has to be able to carry, each more than a panel: **a browser, an iOS simulator and an Android
emulator.** An agent uses one, and you watch and take over in a tab. The first two are built. A change to the design has to
keep all three possible.

They're the same thing to meh: something that sends pictures, and takes clicks and keys. So meh has one tab for that,
and knows nothing of Chrome or phones. Otherwise each new one would be a change to meh.

| | Pictures and input | Tools for the agent |
| --- | --- | --- |
| **Browser** | Any Chromium, over its DevTools protocol. [Tested](#what-was-measured) | `@playwright/mcp` or `chrome-devtools-mcp` |
| **iOS simulator** | [idb](https://github.com/meta/idb), from Meta. [Tried on a Mac](#the-ios-simulator) | Its own, over the same idb |
| **Android emulator** | [The emulator's own service](#the-android-emulator). Only read about | Its own, over the same service |

| Part | Whose |
| --- | --- |
| **The tab,** the way there from another device, and starting and stopping with the thread | meh's |
| **The program behind it,** its tools, and a small bridge from its pictures to meh's | The extension's, on the thread's worker |

### Where it runs

**On a device, without a window.** Next to the thread it reaches the thread's own `localhost` and what the agent built,
and works with every app closed. Any app can show it, also the iPhone one day. You see pictures of it, not the thing
itself.

**Not in the app's own web view,** though that's sharper and nothing to install. WebView2 is a Chromium and Playwright
can drive it, but it's only on Windows. A Mac's is Safari's engine. All of them stop when you close the app, and they're
on the computer you look at, which may not be the one the agent works on.

Ours uses the Chrome, Edge, Brave or Chromium that's there, and says so when there's none. Chrome's small one without a
window, 101 to 126 MB, could be downloaded then. On Ubuntu 23.10 and later it can't start with its sandbox on.

### The tab

- **Each thing that's open has its own,** with its title and icon. Two pages are two tabs, and there's none called
  "Browser". One simulator is one tab, named after its phone. The server lists what's open, and the app follows that list.
- **Only an agent opens one.** A person has a browser and a phone already, so a button to open another would be for nothing.
- **It appears when there's something to see,** and on the overview. It never comes to the front by itself.
- **Closing it puts it away.** What's in it stays open, since an agent may be using it, and the overview still has it.
- **You can use it too.** Click and type, and the agent sees that the next time it looks. That's how you sign in to
  something for it.
- **It costs nothing when it's hidden,** since pictures are only sent while somebody looks. The next is sent only once
  the last has arrived, so a slow connection gets fewer and never falls behind.
- **It's always as wide as the agent's page,** 1280 pixels, and made smaller to fit. If looking changed the size, a page
  could change under the agent. **Fill the window** makes it readable.
- **Until the first picture it says "Starting",** since a phone takes most of a minute.
- **Turn the extension off and it closes,** with what's behind it.

**`preview` stays apart.** It shows *you* a page, in the app's own web view. A live screen is what the *agent* uses. If
people mix them up, one has to go.

### Rules for the ones we make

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

### What the browser can't do yet

- **Show a calendar, a colour picker or the menu of a right-click.** Chrome draws those outside the page too.
- **Copy with a page's own Copy button.** That stays in the browser. Selecting the text and copying it works.
- **Show a page's own icon.** Every page has the same one.
- **Keep others on that computer out.** Playwright reaches Chrome over a port on `127.0.0.1`, which any user of the
  device can open. A pipe would close that, but Playwright's server can't take one.

### The iOS simulator

**It fits, and meh hardly changes.** It's one more package like the browser: a server with tools, and a screen for each
phone that's open. An agent builds the app as the project always does, opens it on a phone, taps through it and looks.
You watch in a panel named after the phone, and tap and type there too. It's `examples/ios-simulator`.

#### What drives it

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

#### Whose simulator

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
- **It goes with the thread.** idb can tie a phone to itself, so that it shuts down when idb ends, also after a
  `kill -9`. That was tried. Archiving the thread or removing the extension also deletes it, in
  [a last run](#what-meh-has-for-it).

**A faster start is a copy.** Set one up once, and copy it for each thread. The copy took 13 s and only about 1 MB, since
APFS shares the rest. How long that one takes to start wasn't measured, so it's for later.

#### Tools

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

**They don't build, and don't read logs.** The agent runs [on the same Mac](extensions.md#a-thread-that-needs-a-mac-runs-on-the-mac), the
project knows how it's built, and `simctl` does the rest. mobile-mcp has 36 tools and Xcode's helpers have more, and an agent reads
every one in each thread.

#### Pictures

| At 604 by 1312 pixels, half its size | A second | Each | Together |
| --- | --- | --- | --- |
| **JPEGs,** 30 asked for | 30 | 66 KB | 2 MB a second |
| **H.264,** 60 asked for | 60 | 5 KB | 0.3 MB a second |

**JPEGs first,** since that's what the panel takes. Only while somebody watches, and only when something moved: idb repeats a
still picture 7 times a second, and the bridge drops those. It took 9% of a core. H.264 is six times less to send and twice
as smooth, but the app would have to decode it, and nobody has looked at those pictures yet. That's for when somebody
watches over a slow connection and it isn't enough.

#### In the panel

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

Copying works too, over the phone's clipboard. Above the phone are home, lock, turn and more. The bridge says
which buttons there are, so meh knows none of them.

#### What meh has for it

None of it knows what a phone is:

| | Also for |
| --- | --- |
| [**`needs` and tags**](extensions.md#two-things-have-to-be-true) | Android, and anything that needs a program on the device |
| **A folder that all threads share,** `MEH_CACHE`, deleted with the extension. idb goes there, downloaded once from its release and checked against a hash in the server | A Chromium, where there's no browser |
| **"Starting" until the first picture** | The browser |
| **A last run before a thread's data goes.** Leave a file called `clean-up` in `PLUGIN_DATA`, and the program starts once more with `MEH_CLEAN_UP` before that folder is deleted. By then the server has usually been gone for hours, and a phone is 2.7 GB outside that folder | Anything that leaves something elsewhere |

Xcode has to be there already, with an iOS to simulate. If either is missing, `open` says which, and the agent tells you.
They take many gigabytes and your Apple account, so that's for [Set up](extensions.md#set-up).

**It's as dangerous as the browser.** The server runs as you. What's on the screen may be from a stranger, and an agent
reads it. The phone starts empty, with no account in it, and you sign in in the panel if an app needs it.

### The Android emulator

**It fits the same way,** and on Linux, a Mac and Windows. Read about, and nothing of it was run: neither the computer this
was written on nor the Mac has Android's SDK.

#### What could drive it

| | Pictures | Touch | |
| --- | --- | --- | --- |
| **[The emulator's own service](https://android.googlesource.com/platform/tools/base/+/studio-master-dev/emulator/proto/emulator_controller.proto)** | A frame whenever the screen changes, at any size. PNG or raw, never JPEG | Up to 10 fingers, live | gRPC, like idb. Comes with the emulator. Google calls it experimental |
| **[scrcpy](https://github.com/Genymobile/scrcpy)'s server** | H.264 | Live | Apache-2.0. One file pushed to the phone. Real phones too |
| **[`android`](https://developer.android.com/tools/agents/android-cli),** Google's command for agents | One at a time | One at a time | Also has the screen as JSON, and starts, stops and makes emulators |
| **adb,** with `screencap` and `uiautomator` | One at a time | One at a time | In every SDK |

**The emulator's own service, and adb for the rest.** It's the same kind of service as idb, so the same bridge can talk to
it, and it says when the screen changed. It has no JPEGs though, and meh's panel takes nothing else. So either the panel
learns PNG, or the bridge makes JPEGs, and Node can't do that by itself. That's the first thing to measure: how large and how
slow a PNG of half a phone's screen is.

#### How others do it

| | |
| --- | --- |
| **[Orca](https://github.com/stablyai/orca)** | scrcpy's server, downloaded from its release. No window. It uses an emulator that's there already, one at a time |
| **[Argent](https://github.com/software-mansion/argent)** | The emulator's own service, behind a closed program. Several copies of one emulator at once, with `-read-only` |
| **[mobile-mcp](https://github.com/mobile-next/mobile-mcp)** | adb, picture by picture |
| **Claude's desktop app** | A pane for iOS only |
| **bb** | Nothing |

Argent's source has the lessons. Never `kill -9` an emulator, or its disk is damaged and it hangs later: use
`adb emu kill`. Give it 4 GB. Start it with `-no-window -noaudio -no-boot-anim -no-metrics`.

#### What differs from iOS

| | |
| --- | --- |
| **Where** | No `needs`. The check looks for an SDK, a system image and a way to run it fast: KVM on Linux, which the user also has to be allowed to open, Apple's own on a Mac, and Windows' own |
| **Installing** | Everybody has to [accept Google's terms](https://developer.android.com/studio/terms) themselves, and we may not pass the SDK on. So meh never fetches it. An agent can, once you say yes |
| **A phone for each thread** | A copy of one emulator with `-read-only` needs no disk of its own, but forgets everything when it stops. One that's kept takes gigabytes. Copies first |
| **Ending** | It has to be asked, and has [30 seconds](extensions.md#it-ends-by-itself). Whether that's enough has to be tried. A copy has no disk to damage |

**After iOS works,** since most of the bridge is shared.

### What they're called

**By what you'd call the thing itself,** as its maker does: **Browser**, **iOS Simulator** and **Android
Emulator**. Apple says simulator and Google says emulator, and so does anybody who looks for one.

- **Not "Xcode Simulator".** Apple calls it Simulator, and Xcode is only where it comes from.
- **The package is the same in lower case,** `ios-simulator`, since that's what agents and tags show.
- **A panel has the name of what's in it,** such as "iPhone 17 Pro", never the extension's.

### Not known yet

- **Moving pictures.** Pictures one by one were enough for a page. For a phone, [idb sends 30 a second](#pictures).

## What was measured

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

**What tools say about themselves,** from each program's own list: the browser's 25 tools are 23 KB, about 5,700 tokens. The simulator's 8
are 3 KB, about 740.
