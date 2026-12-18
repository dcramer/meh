# The conversation page

One HTML file that shows one thread, used by the desktop shell's web view and later the
phone (IA7, IA9). No framework, and nothing is loaded from the network.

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

[`src/proto.ts`](src/proto.ts) has the types that come from Rust: events, summaries, cards. `./dev types`
writes it, from `crates/meh-client/src/page_types.rs`, and a test there fails while it's out of date.
It writes `test/from-rust.ts` too, with what Rust really sends, and `npm run check` holds the types to it.

[`src/bridge.ts`](src/bridge.ts) is everything that crosses between the page and its
host. The host calls `window.meh.*`; the page posts JSON to `window.ipc.postMessage`.
[`dev/host.ts`](dev/host.ts) is a small working host.

## What a host has to do

1. **Serve the page from an origin of its own**, such as `meh://app/`, and blobs from
   the same origin at `/blob/<id>`. A page loaded from a string has no origin, so it
   couldn't fetch them.
2. **Wait for `ready`, then call `start` with a fresh random token**, then `load`. Drop
   every later message without that token: on WebKit an app's frame can post to the same
   channel, and the token is what it can't know.
3. **Serve frames from another origin** at `<frames><thread>/<seq>/<index>`: the HTML of
   that block, after `shown.html` when it's a `resource`, with the policy from [`src/frame-policy.ts`](src/frame-policy.ts) as its
   `Content-Security-Policy` header. `domains` comes from a server, so check it the same
   way. The page only allows frames from `meh-app:` and `http://meh-app.localhost`,
   which is what wry makes of that scheme on Windows and Android.
4. **Refuse every navigation** of the page itself. It never makes one.
5. **Answer `needEvents`** with `append`, one event at a time.
6. **Call `inset`** with how many pixels of the page's bottom its composer covers, and
   **`place`** with the name of the computer the thread runs on, or null when it's this one.
   Links to `localhost` say which computer they mean.
7. **Act on `editMessage`, `removeMessage`, `moveMessage`, `stopAndSend` and `cancelWait`**. The page shows
   what came of them once the log says so.
8. For an `app` call, **look the server up from the block**, not from anything the app said.
