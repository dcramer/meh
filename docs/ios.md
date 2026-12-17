# The iPhone app

How the iPhone app is meant to look, and how agents build and check it. What it's for is on
[its page](../web/site/src/content/docs/docs/phone.mdx). Where the code has proved the plan wrong, this
says what it does instead. Change it when that happens again.

## What it is

A client, like the desktop app. It pairs with a gateway, shows the same threads and sends what you type.
It's a SwiftUI app in `ios/`, with one target for iPhone and one for Mac Catalyst.

| | Native | Shared |
| --- | --- | --- |
| **Sidebar, top bar, composer, pairing, settings** | SwiftUI | |
| **The conversation** | | [`conversation.html`](../crates/meh-app/assets/conversation.html), in a `WKWebView` |
| **Colours, type, words** | | [`DESIGN.md`](../DESIGN.md) and [`look.rs`](../crates/meh-app/src/look.rs) |
| **What it says to the gateway** | | [`api.rs`](../crates/meh-link/src/api.rs), and its `#[serde(default)]` rule |
| **Pairing, the link, the sidebar's order, drafts, what a reply means** | | [`meh-phone`](../crates/meh-phone), over `meh-client` |

SwiftUI only draws. Everything else is the desktop's own Rust, in `crates/meh-phone`, built as a static
library. Swift talks to it in JSON through two C functions: `meh_phone_start` hands it a folder and a
callback, and `meh_phone_ask` sends it an `Ask`. It answers with what it heard: `standing`, `view` for the
sidebar, `page` for JavaScript to run in the conversation, `reply`, `alert` and `trouble`. So the phone sorts
the sidebar, matches an answer to a choice and drives the conversation page exactly as the desktop does.
It keeps only `paired.json` and its key, in Application Support.

## How it looks

The first design was made as screenshots in December 2026. These are its decisions:

- **Threads are in a sidebar on the left,** as on the desktop: Pinned first, then each project. The app opens
  with it out. The button at the top left of every screen, or a swipe from the left, brings it back.
  It slides over the thread and leaves 56 points of it showing, so it works the same on the Mac.
- **Jump to anything** is the field at the top of the sidebar. It narrows the list in place, and finds
  archived threads too.
- **Next:** once you answer, a bar above the composer offers the oldest thread that needs you, as Shift+N
  does on the desktop. It goes only to threads with a question or a sign-in, as `sidebar::waiting` does.
- **No panel.** The desktop's right-hand panel isn't on the phone or iPad. Its tools come from plugins,
  and none of them suits a small screen, so the thread keeps the whole width. Pin and Archive are on the
  desktop for now.
- **Wider windows get columns,** by the window's width, not the device: from 600 points, as on iPad,
  in Split View or Stage Manager, or a Mac window, the sidebar is a 280-point column beside the thread.
  The button at the top left hides it and brings it back, and so do swipes, so an iPad in portrait can
  give the thread the whole screen. Below 600 it slides over, as on an iPhone.
- **On a folding screen** the columns split at the crease, so nothing crosses the fold: threads on the
  left half, the thread on the right. Closed, it's an iPhone.
- **The conversation stays readable:** at most 700 points wide, centred, and the composer lines up
  with it. Settings and New thread are at most 640, and pairing 440.
- **Notifications** have at most four actions, which is Apple's limit: the first three choices, plus a
  text action for your own words. One per question, never repeated. With previews hidden they say only
  "A thread needs you". The badge counts threads that need you.
- **The same scale as the desktop:** Geist at 22, 15, 13 and 12. Rows grow to 44 points so they're easy
  to tap, but the type stays the same size.
- **No tab bar, no sideways swipe between threads, no pull to refresh.** The sidebar is the only top
  level. Since iOS 26, Back works from anywhere on the screen, and the conversation scrolls code sideways.
- **Sentence case everywhere,** notification actions too, though Apple asks for title case there.

Not decided: the push relay that [phone.mdx](../web/site/src/content/docs/docs/phone.mdx) describes.
Without it an iPhone doesn't ring.

## Where agents work: the Mac build

Agents look at screens and run flows on the Mac Catalyst build. It builds and starts in seconds. A
simulator takes minutes and gigabytes. Use the simulator only for what the Mac can't show: the keyboard
and the keys above it, the edge swipe, safe areas, notifications, and iPhone-sized screenshots.

- **Every platform difference sits in `ios/Platform`.** That's every `#if targetEnvironment(macCatalyst)`,
  and a lint rule rejects them anywhere else. Few differences mean the Mac build tells the truth about
  the phone.
- **A Developer menu, Ctrl-Cmd-D,** will stand in for the shake gesture. It isn't built yet.

## Checking a screen

`./dev look` does it for the desktop app, on Linux. On a Mac, `./dev ios look start` starts a throwaway
gateway for the iPhone app, with the same [pretend agents](../scripts/look): a `mehd` whose home is in the
temporary folder, on a port from 7480 to 7499, so it never meets your own meh. A pretend script pairs with
it, starts five threads in a `calc` project, waits until two of them ask something, and writes a link for
the phone. Shots pair with that link, so every screen is the real app talking to a real gateway.
`./dev ios look stop` stops it and deletes its folder.

`./dev ios qa` is the walk-through: in the checkout's own simulator, against a fresh gateway, it pairs
(after a wrong link first), answers a question by tapping a choice in the conversation and another by
typing it, uses Next, Jump to anything, a failed thread, a new thread, every look, Add
device and Unpair. It saves a simulator screenshot of every step in `target/ios-qa/shots`. Look at them:
a step can pass while the screen is wrong. The flow is in [`ios-qa.mjs`](../scripts/ios-qa.mjs).

Not built yet: the desktop and the phone sharing one `./dev look`.

- **The app drives itself.** Debug builds started with `-MehDrive <folder>` read `0001.json`, `0002.json`
  and so on from it, and answer each in `0001.done.json`. They find a control by the name `.named(...)`
  gives it and act in-process: `tap`, `type`, `see`, `gone`, `look`, `tree`, and `page_see` and
  `page_tap` for the conversation, through JavaScript. Each waits up to `within` seconds. It needs no
  permission. A failure answers with everything that was on screen, and `ios-qa.mjs` saves it as
  `seen.json` beside a screenshot.
- **A tap reaches what a person could scroll to.** It prefers what's on screen. So anything hidden must be
  hidden from accessibility too, as the closed sidebar is, or the driver and VoiceOver both find it.
- **XCUITest doesn't run here yet.** On macOS 27, Xcode 26's test helper, DTServiceHub, is refused by the
  kernel as too old, so the runner hangs before it connects. Xcode 27 should fix that, and bring back
  Apple's accessibility audit. On the Mac build, XCUITest's taps report success and reach nothing.
- **The app takes its own screenshots** on the Mac build. A debug build saves its key window as a PNG once
  two frames 300 ms apart match, then exits. That needs no screen recording permission. On the
  simulator, `simctl io` takes them, system alerts and the keyboard included.
- **On the simulator** the device's accessibility runtime must be on, or SwiftUI builds no elements for
  the driver to find. `./dev ios sim` and `qa` turn it on. Wait for an element, never for `simctl launch`
  to return. The first frames after launch are blank.

## Builds in worktrees

Every thread has its own worktree, so none may build from nothing.

- **One compilation cache for every checkout.** Xcode's compilation cache, with one shared store under the
  main checkout, and the checkout's path mapped out of cache keys. Packages are resolved once, keyed by
  `Package.resolved`. DerivedData stays per checkout.
- **Build Swift macro plugins without debug info.** With it, each plugin holds its checkout's path, and
  nothing that uses a macro is ever shared between checkouts.
- **Build folders end in `.noindex`,** so Spotlight skips them.
- **Prune before space runs out.** Below 30 GiB free, a build deletes stale DerivedData first. A broken
  cache gets deleted and rebuilt, never worked around.

## Nothing may wait for a click

Nobody sits at the Mac, and one dialog stalls every run behind it.

- **One signer.** Every build and test runner is signed with the Apple Development certificate in the
  keychain, never ad hoc. macOS ties permissions to the signature, so a new one asks again.
- **In the background.** Runs start with `open -g -n -W` and `-ApplePersistenceIgnoreState YES`, so they
  never take the keyboard or ask to reopen windows.
- **A name per checkout,** so the privacy lists in System Settings tell them apart.

## Several agents on one Mac

A Mac has pools of slots, shared by every checkout. When the process that held a slot dies, the slot
is free again.

| Pool | Slots |
| --- | --- |
| Builds | 3 |
| Mac app runs | 6 |
| Simulators | 2, and only with 10 GiB free |

Nothing holds a build slot and a run slot at once. An app opened for a person holds a run slot until it
closes, so close it when they're done.

## Agents use `./dev`, never `xcodebuild`

`./dev` carries the cache, the signer, the slots and the cleanup. Calling `xcodebuild`, `codesign` or the
app directly is how cold builds and dialogs come back. Each run that starts the app also gets a timer of
5 to 10 minutes, so a hung run wakes the agent instead of stalling it.

| | |
| --- | --- |
| `./dev ios build` | Build the Mac version |
| `./dev ios run` | Build it and open it in the background, for a person. Quit it when they're done |
| `./dev ios build --phone` | Check that the iPhone version compiles, for the simulator |
| `./dev ios sim` | Build the iPhone version and open it in a simulator of the checkout's own, `meh <checkout>`, paired with the `look` gateway if one is running. `./dev ios sim stop` shuts it down |
| `./dev ios qa` | Walk through everything a person does, in that simulator, with a screenshot of every step |
| `./dev ios look start` | Start the throwaway gateway that shots pair with. `stop` stops it |
| `./dev ios shot sidebar dark` | Build it, save one screen in `target/ios-shots`, and quit. Screens are in `Screen`, in `Shot.swift` |
| `./dev ios shot thread dark --thread "Fix add"` | The first thread whose title has those words. Also `--typed` for Jump, `--say` to answer, and `--name` for the picture |
| `./dev ios shot thread dark --size 890x626 --seam` | A Mac window of that size in points instead of an iPhone's, and `--seam` splits the columns in the middle as a folding screen does |

`pair` needs no gateway. Every other screen needs `look start` first.

The shared cache is `target/ios-cache.noindex` in the main checkout, and the slots are files in
`target/ios-slots` there, held with `lockf`.

## Once per Mac, by a person

- An Apple Development certificate in the login keychain.
- `sudo automationmodetool enable-automationmode-without-authentication`.
- `sudo DevToolsSecurity -enable`, so Xcode's tools attach to simulators without asking for a password.
- In **System Settings > Privacy & Security**, the list macOS 27 calls Device Control and Data Access:
  add the program that agents run under.
- Xcode, and `gh` for pull requests.
