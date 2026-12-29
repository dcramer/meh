# The conversation page

One HTML file that shows one thread, in the desktop app's web view and in the iPhone app's. No framework, and nothing is
loaded from the network.

```
npm run dev           # the dev host at http://localhost:4173, with recorded threads
npm test              # turns, sentences, markdown, gaps, secrets
npm run test:browser  # the built page in headless Chrome, hostile content included
npm run bench         # long threads against the budgets, in Chrome and WebKitGTK
npm run check         # types
node --experimental-strip-types test/browser/shots.ts <folder> [state]   # pictures of every state
```

## How it works

An event changes its own turn in the model at once, and the page once per frame. What's drawn is found by its key and
changed in place, never replaced, so a selection survives. Only turns near the window are drawn, and folded work has no
elements at all. The page follows the end, or keeps what you're reading still.

| | |
| --- | --- |
| `src/turns.ts`, `src/items.ts` | The thread as turns |
| `src/formatters.ts` | Every sentence about what happened |
| `src/view.ts`, `src/turn-view.ts`, `src/dom.ts` | Drawing |
| `src/scroll.ts` | Following, and staying still |
| `src/embed/` | What goes before a page an agent made. Built to `shown.html` |

A new state only needs a scene in [`dev/scenes.ts`](dev/scenes.ts): tests open each one at every width, from 280 pixels.

## What an app and the page tell each other

`window.meh.hear(tell)` goes in and `window.ipc.postMessage(json)` comes out. Both are Rust types: `WebviewMessage` in
[`webview_outbound.rs`](../../crates/meh-client/src/webview_outbound.rs) and `WebviewCall` in [`webview_inbound.rs`](../../crates/meh-client/src/webview_inbound.rs). Change
those and run `mise types`, which writes [`src/proto.ts`](src/proto.ts). `npm run check` fails until the page handles it.

**No app writes or reads these itself.** `Conversation` in
[`conversation.rs`](../../crates/meh-client/src/conversation.rs) does, for all of them. An app gives it a `View` that runs a
script and an `Own` with what it can do, passes on what the page posts to `heard`, and does what it `Wants`. The page never
asks which app it's in.

## What keeps a page an agent made locked in

Leave none out:

- **The page, `/blob/…`, `/light/…` and `/preview/…` have an origin of their own,** and frames another.
- **A frame gets the policy that `Serves::frame` returns,** as a header.
- **Each document in a frame has an address made for it,** which nobody can guess. It works once, and only until the frame is gone:
  a frame that leaves, also for its own address, gets nothing of any card. The card is loaded again once, and then
  says there was no answer. On the iPhone a frame can't leave at all.
- **A domain is open while a frame that named it is there,** for every frame in the app. So a frame's policy still has to say what
  only that frame may reach.
- **The page itself never goes anywhere.** A frame can't leave meh: the page's policy names no other place.
- **Only the page's own frame is listened to,** and what comes without the page's token is dropped, because on WebKit a frame
  can post to the same channel.
- **Annotating an embedded HTML or 3D frame is parent-mediated.** The trusted parent owns the `Annotate` toggle, overlay,
  block identity, and sending `replyTo`; the guest only answers one-shot hit-test requests matching a parent-generated request ID,
  and all returned labels, rects, and excerpts are clamped before use. Unsolicited guest messages are ignored.
