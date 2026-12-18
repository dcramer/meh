# The conversation page

One HTML file that shows one thread, in the desktop app's web view and in the iPhone app's.
No framework, and nothing is loaded from the network.

```
npm install           # esbuild, TypeScript and the fonts
npm run build         # dist/conversation.html and dist/shown.html
npm run dev           # the dev host at http://localhost:4173, with recorded threads
npm test              # turns, sentences, markdown, gaps, secrets, frame policy
npm run test:browser  # the built page in headless Chrome, hostile content included
npm run bench         # long threads against the budgets, in Chrome and WebKitGTK
npm run check         # types
```

Pictures of every state, light and dark, wide and narrow:
`node --experimental-strip-types test/browser/shots.ts <folder> [state]`.

## How it works

| File | What it does |
| --- | --- |
| `src/turns.ts`, `src/items.ts` | The thread as turns. One event changes its own turn and nothing else. |
| `src/words.ts` | Every sentence about what happened. |
| `src/view.ts` | Draws the turns near the window. The others are only room of about their height. |
| `src/turn-view.ts` | One turn: your message, a line for how it's going, its work, its answer. |
| `src/scroll.ts` | Follows the end, or keeps what you're reading still. |
| `src/dom.ts` | `patch` changes elements in place, so a selection and a running mark survive. |
| `src/shown/` | What goes before a page an agent made: the app's look, and a script that tells how tall it is. Built to `shown.html`. |
| `src/look.css` | Colours and fonts, for this page and for those. |
| `src/tray.ts`, `src/waits.ts` | What waits for the agent, and what the agent waits for. |

An event changes the model at once and the page once per frame. What's drawn is found by its
key and changed, never replaced. Folded work and closed steps have no elements at all.

[`src/proto.ts`](src/proto.ts) has the types that come from Rust: events, and everything the page and its app
tell each other. `./dev types`
writes it, from `crates/meh-client/src/page_types.rs`, and a test there fails while it's out of date.
It writes `test/from-rust.ts` too, with what Rust really sends, and `npm run check` holds the types to it.

It fits any width from 280 pixels, by mouse and by finger. `test/browser/layout.ts` opens every scene of
[`dev/scenes.ts`](dev/scenes.ts) at each width, folded and unfolded, with its own words and with very long ones, and
looks for text that's cut off or overlaps, for anything that scrolls sideways and for controls too small to tap. A new
state only needs a scene.

## How an app talks with it

One function goes in and one comes out:

- **`window.meh.hear(tell)`** tells the page something. What it can be told is `Tell` in `src/proto.ts`, from `Tells` in
  [`tells.rs`](../../crates/meh-client/src/tells.rs).
- **`window.ipc.postMessage(json)`** is what the page says: `Call` in `src/proto.ts`, from `Said` in
  [`said.rs`](../../crates/meh-client/src/said.rs).

To add something, change the Rust type and run `./dev types`. `npm run check` fails until the page handles a new `Tell`, and
`test/browser/hears.test.ts` tells it one of each, as Rust writes them.

**No app writes or reads these itself.** `Conversation` in
[`conversation.rs`](../../crates/meh-client/src/conversation.rs) does it for all of them: it follows the thread, tells the
page what's new, checks who's speaking and answers what the page asks for. What's left for the app comes back as `Wants`.

## What an app has to do

In Rust:

1. **Give `Conversation` a `View`**, which only runs a script in the page, and an `Own`. Its `Host` says what the app can
   do: whether it has a panel to open things in, settings to go to, and where its frames are. The page never asks
   which app it's in, so say what's true of yours.
2. **Pass on what the page posts** to `heard`, and do what it `Wants`: copy, open a link, save a file.
3. **Call `set_up`** when the theme or the names change, `shows` when the threads do, and `set_inset` with how many pixels
   of the page's bottom the composer covers.

[`crates/meh-app/src/page.rs`](../../crates/meh-app/src/page.rs) does this on the desktop. A phone app doesn't have to:
[`meh-phone`](../../crates/meh-phone) does it for the phones, and hands the app the script to run as `page`.

In the web view, whatever it's written in:

| | iPhone, in [`PageView.swift`](../../ios/Meh/PageView.swift) | What Android has for it |
| --- | --- | --- |
| Run a script | `evaluateJavaScript` | `evaluateJavascript` |
| `window.ipc`, in the page and never in a frame | A script message handler | `addWebMessageListener`, for the page's origin only |
| Serve the page and `/blob/<id>` from one origin, frames from another | A `WKURLSchemeHandler` for `meh:` and `meh-app:` | `shouldInterceptRequest` for `http://meh.localhost` and `http://meh-app.localhost` |
| Line the composer up with the text | `Column.swift` | A file of its own, written by `./dev types` as that one is |

There's no Android app yet, so that column is from Android's documentation and nobody has tried it. The page
lets frames come from both `meh-app:` and `http://meh-app.localhost`.

These keep what an agent or a connector made from reaching the page, the gateway or the network. Leave none out:

- **The page has an origin of its own.** One loaded from a string has none, and couldn't fetch blobs.
- **A frame gets the `Content-Security-Policy` that `Serves::frame` returns** with it, as a header.
- **Every navigation of the page is refused.** It never makes one.
- **Only the page's own frame is listened to**, and `Conversation` drops what comes without the token it gave the page. On
  WebKit a frame can post to the same channel, and the token is what it can't know.

[`dev/host.ts`](dev/host.ts) is a small working host in TypeScript, for `npm run dev`.
