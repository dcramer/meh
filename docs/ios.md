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
| **The conversation** | | [`web/conversation`](../web/conversation), in a `WKWebView` |
| **Colours, type, words** | | [`DESIGN.md`](../DESIGN.md) and [`look.rs`](../crates/meh-app/src/look.rs) |
| **What it says to the gateway** | | [`api.rs`](../crates/meh-link/src/api.rs) and [`api/`](../crates/meh-link/src/api), and their `#[serde(default)]` rule |
| **Pairing, the link, the sidebar's order, the open conversation, drafts** | | [`meh-phone`](../crates/meh-phone), over `meh-client` |

SwiftUI only draws. Everything else is the desktop's own Rust, in `crates/meh-phone`, built as a static
library. Swift talks to it in JSON through C functions: `meh_phone_start` hands it a folder and a
callback, and `meh_phone_ask` sends it an `Ask`. `meh_phone_raise_fence` starts the proxy described below, and three more are for [speech](#speech-to-text). It answers with what it heard: `standing`, `view` for the
sidebar, `page` for JavaScript to run in the conversation, `reply`, `alert` and `trouble`. So the phone sorts
the sidebar, matches an answer to a choice and drives the conversation page exactly as the desktop does.
It keeps only `paired.json`, its key, `drafts.json`, `answers.json`, `diagnostics.json`, the speech model and the folder
`outbox`, in a folder in Application Support that stays out of backups: the key is this phone's alone, and an old outbox
mustn't come back with a restored phone.

## How it looks

The first design was made as screenshots in December 2026. These are its decisions:

- **Threads are in a sidebar on the left,** as on the desktop: pinned ones first, without a heading, then each project. The app opens
  with it out. On a phone, the button at the top left of every screen, or a swipe from the left, brings it back.
  It slides over the thread and leaves 56 points of it showing, so it works the same on the Mac.
- **The sidebar is the desktop's:** the name with **Jump to anything** as an icon on the right, New thread as a row, the
  list, and Usage and Settings as rows at the bottom.
- **Jump to anything** turns the top of the sidebar into a field. It narrows the list in place, and finds archived
  threads too. Leaving it empty brings the name back.
- **Its list has the desktop's rhythm,** with just enough added for a finger: rows are 36 points, subthreads 34, New thread,
  Usage and Settings 38, with the desktop's own gaps between them. `Size` has them all.
- **Next:** once you answer, a bar above the composer offers the oldest thread that needs you, as Shift+N
  does on the desktop. It goes only to threads with a question or a sign-in, as `sidebar::waiting` does.
- **No panel.** The desktop's right-hand panel isn't on the phone or iPad. Its tools come from plugins,
  and none of them suits a small screen, so the thread keeps the whole width.
- **Usage** is above Settings, at the bottom of the sidebar. The desktop has it on each profile's page. A phone is for a
  glance, so it has every profile on one screen, with its limits first. `meh_client::limits` and `meh_client::usage` say
  it, as on the desktop. An older gateway still says the limits, and the total says it needs a newer `mehd`.
- **A thread's menu** is the … at the top right, or a long press on its row: Pin, Rename and Archive, or Restore. It
  has the desktop's words, and asks before it archives what's running. A change shows at once, through
  `meh_client::changes`, and is taken back with a word of why if the gateway refuses it. The phone never asks about
  unsaved work, because it can't ask a worker: those worktrees stay, and the thread's menu on the desktop can delete them.
- **A new thread says where it runs.** Beside the project are the device and the profile, each only when there are two
  or more to choose from. What's picked at first, what's refused and the note above the composer come from
  `meh_client::compose`, as on the desktop. There are no tags yet, and no model or effort: a device has to be asked for
  its models, and a phone may not ask one.
- **A thread whose device is off says so.** One you've had open stays readable, with a line above the composer. Without
  a copy, the desktop's words stand where the conversation goes.
- **Wider windows get columns,** by the window's width, not the device: from 600 points, as on iPad,
  in Split View or Stage Manager, or a Mac window, the sidebar is a column beside the thread, 280 to 320 points
  wide.
  Only its button hides it and brings it back, so an iPad in portrait can give the thread the whole screen: there's no
  swipe for a column. Below 600 it slides over, as on an iPhone, and there you can swipe.
- **With columns, the thread is a sheet,** as on the desktop: the ground is the sidebar's, to every edge of the screen, and
  the thread, New thread or Settings lies on it with round corners and no line between them. `Layout.gap` keeps it 16
  points from the edges and from the sidebar, twice the desktop's 8, since the screen's corners are round and you hold it.
  Where iOS keeps more for the clock or the home indicator, that counts instead. The hide button is at the top of the
  sidebar. Once it's hidden, its button is at the top left of the sheet. On a narrow phone the thread fills the screen.
- **On iPhone Duo,** open, the window is 951 by 669 points, so it has columns. Half folded like a book,
  the columns split at the crease, so nothing crosses the fold: threads on the left half, the thread on
  the right. iOS 27.1 reports the crease as a `division` reserved region only while it's folded, and the
  app follows that, with 16 points free on both sides: flat, it's the usual column. Closed, it's an iPhone. Folding keeps the
  thread and the draft. Apple says to lay out by reserved regions, not by the hinge's angle.
- **The conversation stays readable:** at most 700 points wide, centred, and the composer lines up
  with it. Settings is at most 640, and pairing 440.
- **New thread's composer is as wide as a thread's,** with the greeting right above it. In a sheet they're in the
  middle, as on the desktop. On a narrow phone they're at the bottom, near your thumb, where the thread has its composer.
- **The message field is our own `UITextView`,** in `MessageField.swift`. The one behind SwiftUI's `TextField` answers
  `canPerformAction` and `paste` itself, for words only, so with a picture copied iOS never offered Paste. A
  `pasteConfiguration` doesn't change that, not even in a `UITextView` of our own. Overriding those two does.
- **Pairing is by camera.** Add device on the desktop has iPhone or iPad, which shows the invitation as a
  QR code of a `meh://pair/` link. The Camera app offers to open it in meh, which pairs at once, and meh's
  own pair screen is a viewfinder that does the same. Pasting the link is the fallback, and the only way
  where there's no camera: the simulator and the Mac. Nobody types a code.
- **It pairs as its model,** such as iPhone 18 Pro. iOS tells apps only "iPhone" or "iPad", unless Apple grants them the
  `user-assigned-device-name` entitlement, and then the phone's own name is used. The models are in
  `meh-phone/src/naming.rs`. One that's missing there pairs as iPhone or iPad, so add Apple's new ones each autumn.
- **The bell** is beside Settings at the end of the sidebar, as on the desktop, and opens a screen instead of a popover:
  what's unread, then **Show all** for the last 30 days, with Back at the top left and Clear all at the top right. Swipe
  a row, or hold it, to mark it as read or unread, or restore its thread. `meh_client::notifications` decides what's in both.
- **Notifications** have at most four actions, which is Apple's limit: the first three choices, plus a
  text action for your own words. One per question, never repeated. With previews hidden they say only
  "A thread needs you". The badge counts threads that need you.
  Threads that finished together share one, which opens the bell's screen. What you've read or answered on any
  device is gone from Notification Center once the app hears of it.
- **It looks like the desktop.** Only the layout is its own: [DESIGN.md](../DESIGN.md#the-same-in-every-app) says
  what's shared. Geist at 22, 15, 13 and 12, the same marks on the right of a row, the same icons, never SF Symbols,
  and the same grouped rows in settings. Rows and buttons grow so they're easy to tap, but the type stays the same
  size. `Kit.swift` has the pieces. An icon the Rust side can name needs its drawing in `Assets.xcassets/Icons`, and a
  test in `meh-phone` checks that.
- **The composer lines up with the page.** Its ground goes as far as a card's and its words start where the
  conversation's do. `Column.swift` and the page's `column.css` are both written from `meh-client/src/column.rs`,
  by `./dev types`.
- **`$` or `/` lists skills above the composer,** in the desktop's popup, with rows of 44 points. `Menu` and `given` in
  [`skills/menu.rs`](../crates/meh-client/src/skills/menu.rs) find, order and write them. `skills.rs` in `meh-phone` hands
  that to `Skills.swift`, which draws it. A phone may not ask a worker, so it lists only what you picked in meh. The list
  goes no higher than the top bar, and the rest scrolls. With a keyboard attached, the arrows, Enter and Tab work as on
  the desktop, except that Enter never sends: it starts a new line. Esc should close it, but no test can press it.
- **Dragging the conversation puts the keyboard away,** as soon as the drag starts. The page can't see a touch
  inside a frame, so the app listens for the drag beside WebKit's own gestures. The keyboard can't follow the
  finger, as it does in Messages.
- **Pages an agent shows and connectors' apps run in the conversation,** as on the desktop and as tall as what's in
  them. One wider than the screen scrolls sideways inside its frame. There's no panel, so there's no Open.
- **What the page asks for is one Rust type,** `Said` in [`said.rs`](../crates/meh-client/src/said.rs), and both apps match
  all of it, so a new one doesn't compile until the phone has an answer too. Swift only opens links, fills the clipboard
  and offers a file to save.
- **A thread counts as read once you can see it:** the sidebar isn't over it and the app is in front. The app
  opens with the sidebar out, so a thread behind it stays unread.
- **A long thread opens at its end,** as on the desktop: its newest 30 turns first, then the older ones, and a
  turn's work when you open it. Older turns go in above what you read, so the page has to move its scroll position.
  While a fling goes on, WebKit on iOS takes that back and you'd land somewhere else. So on a phone, `whenStill` in
  `scroll.ts` waits until the finger is up and the scrolling has stopped. The threads you had open stay in memory.
- **Nothing but a finger stops a fling.** On iOS 26, any change to the scroll position ends it at once; iOS 27 goes on. Turns
  above are drawn as you get near them and are rarely as tall as the space kept for them. So while a finger or a fling
  moves the page, `scroll.ts` takes the difference from a margin above the turns. Once it's still, that goes into
  the scroll position. The page doesn't follow what's new meanwhile either.
- **Nothing typed is lost to a crash.** `meh-phone` keeps drafts in `drafts.json`, under the desktop's
  keys: a thread's ID, or `new`. Swift saves what's typed 400 ms after the last key, at once before sending,
  and when the app leaves the screen. Drafts stay on the phone: they're never sent to the
  gateway, and unpairing deletes them.
- **What you send waits as on the desktop,** in the same outbox: `Board` in
  [`board.rs`](../crates/meh-client/src/board.rs). It's in the conversation at once, and says what it waits for or why
  it wasn't sent, with Send, Edit and Remove. A new thread is in the sidebar at once too. iOS stops the app soon after
  you leave it, so what waits goes when it's open again.
- **What an older app left waiting is taken over once.** It had an outbox of its own in `drafts.json`. `Drafts::hand_over`
  moves it, with the same IDs, before anything is sent. The words that app had put back in the message box become a
  message that wasn't sent.
- **An answer is never sent again by itself.** It leaves the composer at once. If the app can't tell whether it arrived,
  or was closed before it heard back, it looks in the thread. What you typed is back in the composer, above what was typed
  since, if it isn't there or the app couldn't look for 15 seconds. If it turns out to have arrived after all, it leaves
  again. A question can have changed by then, so only a person sends it again.
  An answer given in a notification goes only to the question it showed.
- **No tab bar, no sideways swipe between threads, no pull to refresh.** The sidebar is the only top
  level. Since iOS 26, Back works from anywhere on the screen, and the conversation scrolls code sideways.
- **The app says which time zone it's in,** when it starts and each time it comes to the front. On an iPhone, Rust
  can't find it by itself and takes UTC, so it said good night in the afternoon. The simulator reads the Mac's, and hides that.
- **Sentence case everywhere,** notification actions too, though Apple asks for title case there.

What it reports to Sentry, and why that has no traces, is in [telemetry.md](telemetry.md#the-iphone-app).

A suspended app can't ring, and its connection can look alive for a while. So 20 seconds after it leaves the screen, the
app ends its connection with `falls_asleep`. The gateway then keeps what came for the next app that connects, instead of
ringing a phone that doesn't hear it.

Not decided: the push relay that [phone.mdx](../web/site/src/content/docs/docs/phone.mdx) describes, with a spec in
[#219](https://github.com/dcramer/meh/issues/219). Without it a locked iPhone doesn't ring.

## Speech to text

What it does for people is on [its page](../web/site/src/content/docs/docs/speech.mdx#on-a-phone). There are two engines, and
`Speech.swift` picks one. Apple's is the default: `Apple.swift` gives `SpeechAnalyzer` the samples, iOS keeps the model, and
Rust only puts the words in the draft. Where iOS hasn't got it, the app uses Nemotron and shows no choice. **That includes the
simulator,** so Apple's engine only runs on a phone or in the Mac build.

Nemotron runs in the app, on a thread of `meh-phone`, because iOS doesn't let an app start a program. `meh_phone_speech` takes what to do,
`meh_phone_hear` takes samples as the microphone gives them, and `meh_phone_write` puts words in a draft. Rust makes 16 kHz of
whatever rate they come in, so a headset that takes over halfway changes nothing.

- **iOS refuses the GPU to an app in the background,** and the model has to be opened again after an error. So when the app
  leaves the screen, `Gate` shuts: the model goes, the samples stay, and the text is made when the app is back.
- **An empty `.part` file says the model is wanted.** `Remove` deletes it, and so does picking Apple's halfway.
- **The simulator has no Metal for this engine,** so it's built without and runs on the processor. That's fast enough there. The
  Mac build has Metal.
- **A touch under 0.7 seconds is a tap,** by the time of the touch itself. The keyboard opens on the same touch and can hold
  up the app, so measuring when the app hears of it took slow taps for holds, and stopped listening at once.
- **To try it without a microphone,** start a debug build with `-MehHears <recording.wav>`. It hears that each time you talk.
  With `MEH_SPEECH_MODELS=http://127.0.0.1:<port>` in its environment, the model comes from there instead of Hugging Face.
  `simctl` passes on what's called `SIMCTL_CHILD_MEH_SPEECH_MODELS`.

## Where it differs from the desktop

Both apps have the same `Conversation` and `Board` from `meh-client`, as [architecture.md](architecture.md#clients) says.
Only these differ, on purpose:

| | Desktop | iPhone |
| --- | --- | --- |
| **A typed answer while the gateway or the worker can't be reached** | It stays in the composer, which says why | It's tried, and comes back if it failed. The app has often only just been opened, and connects while you type |
| **Send while you dictate** | Stops listening, and you press it again to send | Stops, waits for the last words and sends. A thumb shouldn't have to tap twice |
| **An agent is working** | A grey outline flashes | Light runs through the thread's title and the last line. A small empty circle looks like something to tick |
| **Open changes, a file or a large block** | In the panel | Says that it's on your computer |
| **Sign in, Update now and Change limit** | Goes there | Says that it's on your computer |
| **Skills after `$` or `/`** | What the agent has in that project | What you picked in meh |
| **Keys and where you were in a thread** | Yes | No. A thread opens at its end |
| **Traces** | Yes | [None](telemetry.md#the-iphone-app) |

## Pages in the conversation aren't trusted

An agent or a connector wrote them, so what holds them on the desktop has to hold them here. `meh-phone` finds the
page and its policy with the desktop's own `meh_client::frames`, and Swift passes the bytes on at `meh-app://frame/`.
WebKit leaves some ways out that the policy doesn't close, and `PageView.swift` closes them:

| Way out | What closes it |
| --- | --- |
| `preconnect` ignores the policy, and looking up a name is enough to carry data out | The web view's only way to the network is `meh_client::fence`, a proxy in the app that refuses every host a connector didn't name. There's no failover |
| iOS goes around the proxy to the device's own addresses, unlike macOS | A content rule refuses every address that's a number. If the rule won't compile, no such page shows. So a connector can name a host on the phone, but not an IP address |
| WebRTC ignores the proxy | It's deleted in every frame before its scripts run |
| A frame can post to the app | Only the main frame on the page's own address is listened to. The page's token is a second lock |
| A frame can navigate itself | It loads only what the conversation gave it. A navigation never opens the browser, only the page's `openLink` does |
| Clipboard, sharing, downloads, camera, microphone, motion, files | Deleted or refused |

iOS closes the sockets of an app that sleeps, so the proxy is raised again, on another port, each time the app comes back.
`FrameTests` shows a page that tries all of it, with [`escape.mjs`](../scripts/look/escape.mjs), while the test listens for
anything that gets out. Add to that page when you find another way. To see that the test still catches something, leave out
the content rules and run it.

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
it, starts five threads in a `calc` project, waits until two of them ask something, pairs a
second device called `studio`, and writes a link for the phone. The skills of `acme/skills` and `acme/runbooks` are on, from the
desktop's pretend GitHub. `node scripts/ios-look.mjs second-off` stops the second
device, to see a thread whose device is off. Shots pair with that link, so every screen is the real app talking to a real gateway.
`./dev ios look stop` stops it and deletes its folder.

`./dev ios qa` is the walk-through: in the checkout's own simulator, against a fresh gateway, it pairs
by handing the app a `meh://pair/` link, as the Camera app would (after a wrong link first), answers a question by tapping a choice in the conversation and another by
typing it, reads and unreads what's under the bell, uses Next, Jump to anything, a failed thread, a new thread, every look, Add
device and Unpair. Where the sidebar is a column, it also hides it and brings it back. It saves a simulator screenshot of every step in `target/ios-qa/shots`. Look at them:
a step can pass while the screen is wrong. The flow is in [`ios-qa.mjs`](../scripts/ios-qa.mjs).

Not built yet: the desktop and the phone sharing one `./dev look`.

- **The app drives itself.** Debug builds started with `-MehDrive <folder>` read `0001.json`, `0002.json`
  and so on from it, and answer each in `0001.done.json`. They find a control by the name `.named(...)`
  gives it and act in-process: `tap`, `act` for what a swipe or a hold offers, `type`, `see`, `gone`, `look`, `tree`, `open_link`, and `page_see` and
  `page_tap` for the conversation, through JavaScript. Each waits up to `within` seconds. It needs no
  permission. A failure answers with everything that was on screen, and `ios-qa.mjs` saves it as
  `seen.json` beside a screenshot.
- **A tap reaches what a person could scroll to.** It prefers what's on screen. So anything hidden must be
  hidden from accessibility too, as the closed sidebar is, or the driver and VoiceOver both find it.
- **XCUITest does what the driver can't:** real swipes, choosing from a menu, turning an iPad, moving the Duo's hinge with
  `XCUIDevice.shared.hinge`, and Apple's accessibility audit, in light and dark. `./dev ios uitest` runs
  it against a fresh gateway. It needs Xcode 27 on macOS 27: Xcode 26's test helper is refused by the
  kernel there. On the Mac build, XCUITest's taps report success and reach nothing.
- **XCUITest's keys aren't all real.** `typeText` types an arrow as a letter, so press keys with `typeKey`. Enter is
  `typeKey("\n")`: `.return` and `.escape` never reach the app. Tap a field by coordinate, or its cursor is at the start.
  On the Duo no plain key arrives, in any field, so tests that need one are skipped there. Cmd+V does, but the first press
  is often lost. After any of these the simulator thinks it has a keyboard, and stops showing the one on its screen.
- **XCUITest's coordinates turn with the screen,** and the Duo's inner screen is natively portrait. So
  `app.frame` is portrait while elements are landscape, and its screenshots come out on their side.
  Measure from elements and `app.windows.firstMatch`, and swipe from an element's coordinate.
- **The Duo simulator has two screens.** `simctl io screenshot` needs `--display` there, and it starts
  closed.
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
| `./dev ios qa --on ipad` | The same on an iPad mini, or `duo` for an iPhone Duo. `sim` and `uitest` take `--on` too |
| `./dev ios device` | Build it for the iPhone connected to this Mac, signed with the team's wildcard profile, install it and open it |
| `./dev ios testflight` | Build it for the App Store and upload it to TestFlight, signed through the Apple account Xcode is signed in to, which macOS keeps from it while the screen is locked, or through [a key](#testflight-from-a-locked-mac), which works then too. The build number is the count of commits, so build from an up-to-date `main`. The internal group gets it as soon as Apple has processed it, with no review, and the app declares only exempt encryption, so nothing asks about export compliance |
| `./dev ios uitest` | The XCUITests: swipes, turning, folding and Apple's accessibility audit. Name one, such as `LayoutTests`, to run only it |
| `./dev ios look start` | Start the throwaway gateway that shots pair with. `stop` stops it |
| `./dev ios shot sidebar dark` | Build it, save one screen in `target/ios-shots`, and quit. Screens are in `Screen`, in `Shot.swift` |
| `./dev ios shot thread dark --thread "Fix add"` | The first thread whose title has those words. Also `--typed` for Jump, `--say` to answer, and `--name` for the picture |
| `./dev ios shot thread dark --size 1180x820` | A Mac window of that size in points instead of an iPhone's |

`pair` needs no gateway. Every other screen needs `look start` first.

The shared cache is `target/ios-cache.noindex` in the main checkout, and the slots are files in
`target/ios-slots` there, held with `lockf`.

## TestFlight from a locked Mac

With an App Store Connect key, `./dev ios testflight` doesn't need Xcode's own sign-in. An admin makes one under **Users
and Access > Integrations > App Store Connect API**, as a team key with the Admin role. Its ID is in the file's name, and
the issuer ID is above the list of keys:

```sh
mkdir -p -m 700 ~/.appstoreconnect/private_keys
mv ~/Downloads/AuthKey_*.p8 ~/.appstoreconnect/private_keys/
chmod 600 ~/.appstoreconnect/private_keys/*.p8
git config meh.appleKey <key ID>
git config meh.appleIssuer <issuer ID>
```

It can do what an admin can, so it never goes in a repository, a message or a log.

## Once per Mac, by a person

- An Apple Development certificate in the login keychain.
- `sudo automationmodetool enable-automationmode-without-authentication`.
- `sudo DevToolsSecurity -enable`, so Xcode's tools attach to simulators without asking for a password.
- In **System Settings > Privacy & Security**, the list macOS 27 calls Device Control and Data Access:
  add the program that agents run under.
- Xcode, and `gh` for pull requests.
