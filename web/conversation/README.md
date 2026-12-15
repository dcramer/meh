# The conversation page

One HTML file that shows one thread, used by the desktop shell's web view and later the
phone (IA7, IA9). No framework, and nothing is loaded from the network.

```
npm install           # esbuild, TypeScript and the fonts
npm run build         # dist/conversation.html
npm run dev           # the dev host at http://localhost:4173, with recorded threads
npm test              # grouping, sentences, markdown, gaps, secrets, frame policy
npm run test:browser  # the built page in headless Chrome, hostile content included
npm run check         # types
```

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
   that block, with the policy from [`src/frame-policy.ts`](src/frame-policy.ts) as its
   `Content-Security-Policy` header. `domains` comes from a server, so check it the same
   way. The page only allows frames from `meh-app:` and `http://meh-app.localhost`,
   which is what wry makes of that scheme on Windows and Android.
4. **Refuse every navigation** of the page itself. It never makes one.
5. **Answer `needEvents`** with `append`, one event at a time.
6. For an `app` call, **look the server up from the block**, not from anything the app said.
