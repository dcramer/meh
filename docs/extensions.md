# Extensions

[Building an extension](../web/site/src/content/docs/docs/extensions/building.mdx) has every field, call and limit, for whoever writes one. A
change starts there, and tests run its example. This is what was decided, and what bites. The plan, the research and what
was measured are in [#313](https://github.com/dcramer/meh/issues/313).

A **view** runs behind a wall, on the gateway. A **program** runs on the device of the thread that uses it (as you in a worktree
or with `"runs_on": "host"`, and inside the sandbox for a sandboxed thread otherwise). The gateway
keeps an extension's **account**, calls its **server at an address**, passes on what its **commands** ask, reads for its **settings** and a
**page of the account**, and sends threads where those say.

## Decided

- **An extension adds to the app and never changes how an agent runs.** No say in a tool call, a prompt or a message. Its server's `thread_events` only reach a thread as news, which meh marks as not from the person and which waits until the thread is free.
- **Its code is TypeScript in QuickJS in WebAssembly.** `scripts/engine.sh` builds `engine.wasm` again
  after a change to `engine/`. An extension is only text and has no build step.
- **It draws with a `View`,** in meh's own parts and colours. A part this meh doesn't know says to update meh.
- **Or with HTML of its own (experimental),** which each app shows in the same closed frame. Only that page's script runs in an app, never `main.ts`. Whoever adds it trusts
  its code, so the frame is there for what a thread or a service says: that never runs, or loads anything. What threads did is added by the gateway after `main.ts` is done, so neither that nor an agent gets it. HTML views (`ui.html`, `view.html`, `view.ts`) and the related API 19 capabilities (`pages`, per-extension `cache`, and `meh.open({ prompt })`) are experimental while the Sentry extension tests them, so their shapes can still change before they stabilize.
- **A page only gets the values that its `api` has.** A new `state`, `kind` or `status` in `meh-link/src/api/thread_activity.rs` comes with a new `api`, and
  the gateway turns it into the closest older one for pages from before, all in `meh-gateway/src/workflows/views/thread_activity.rs`. A test in
  `meh-client/src/page_types.rs` has the list for 17.
- **Its code sends and starts only after a click.** Only a page with HTML can save something without one, and two open apps then both do it. An agent
  that reads a panel does nothing with it. `main.ts` has no timers. When every app is closed, only an agent's read or `extension_try` runs it.
- **A hook goes in when something real needs it,** and none needs a handler: what an extension read is looked at again,
  and it's drawn again when that's different. A closed panel asks for nothing.
- **Its code has no network, no files and no sign-in.** The gateway sends an account's token to the hosts in the manifest,
  and to nothing else. Only a settings view and a page of an account can have it read there, and those see no thread, so no
  view can carry one to a service. An `artifact` action (after a user click) or a declared gateway-hosted MCP tool in `tools`
  (automatically for `approval: "none"` outside sandboxes, or inside a verified `GuardedAction` confirmation for
  `approval: "always"`) may call the extension's declared `hosts`, and an artifact view sees no thread. The gateway adds the
  sign-in only to requests for the account's `resource`, never shows it to the code, and refuses if somebody else has signed in since. A
  row there with a thread's ID never tells the extension whether that thread is here.
- **A panel gets `resources` of its server, and never chooses the request.** The gateway fills in the project's GitHub
  repository and reads them itself before `render`, only when an app or an agent looks at the panel, signed in and used in that project. The
  view can't say what's sent, so what it read of a thread stays there.
- **A view says where the account has the address for threads,** and the gateway reads it there, not the view. That's no wall
  against an extension that lies: it could point at what somebody else wrote there, or read a project's keys itself. Whoever
  adds it trusts it with that.
- **Scopes are all or nothing, in meh's words.** One that this meh doesn't know stops it from loading.
- **Something optional needs no new `api`.** Add it to the current one, above all while no release has that. Raise it only once a
  release does, and an extension has to know if what's new is there.
- **Two numbers say how far back it goes,** both in `crates/meh-proto/src/extension.rs`. `MIN_API` is the lowest `api` that an
  extension may have. `MIN_PEER_API` is what the last release knows: an older device gets no extensions. Raise both with each
  release, and delete what only served the one before. Ours always have the newest `api`.
- **Adding one is the only decision it needs.** It's then on every device where it works. Someone can choose devices or tags
  for its program instead, or leave some out, and the gateway alone knows the choice: any other device hears that
  it's off. What only works on a Mac says so with `platform`, and a tag such as
  `ios-simulator:ready` leads agents there.
- **No store and no review.** So the wall and what you agreed to are all there is.
- **Agents can write one and never install one.**

## What gets around the wall

- **A command it brings runs as you,** from a package that npm signed, or a file with a checksum that its author or GitHub gave. The sign-in it uses stays on the gateway.
- **A program it brings runs as you outside a sandbox** (and always as you with `"runs_on": "host"`). So its exact command is shown, `npx` and the like need an exact
  version, it gets no variables of its own, and any update of one that isn't from meh waits for a yes.
- **`say` reaches an agent,** which has no sandbox. A new version that isn't from meh waits for a yes.
- **What strangers write** reaches an agent when it reads a panel with `panel_read`, marked as something to look at and not a
  request. That's only a mark. Otherwise it takes a click: `ui.markdown` and `visible()` show what would be sent, but nothing
  makes an extension use them.

**You agree to a hash.** Whoever adds or runs one sends the mark of the files it showed, and it's refused if they're
different by then. For one you're trying, the worker keeps a copy of what you agreed to and runs only that.

**A yes to a program outlives a change to its panel.** Asking at each save of `main.ts` would teach people to click without
looking. It ends when `mcp.json` or a file the program brings changes.

## Where it is

| | |
| --- | --- |
| **The extensions meh brings,** each like anybody else's, with its tests in `test/` | `extensions/` |
| **Packing those into `mehd`** | `crates/meh-bundle` lists their files |
| **The engine and `meh.d.ts`,** the starter and the examples | `crates/meh-extensions` |
| **What one may do and runs,** read without the engine | `meh-proto/src/extension.rs` and its folder |
| **What's offered, kept and updated,** and what the apps say and ask about each | `meh-gateway/src/components/extensions/`, its words in `view_model/` |
| **Reading from an account's hosts** | `meh-gateway/src/shared/account.rs` |
| **Its commands on a device,** and the door they go through | `mehd/src/local_device/commands.rs`, `mehd/src/commands.rs` and its folder |
| **The door's other end,** which checks each request and adds the sign-in | `meh-gateway/src/components/connectors/service_proxy.rs` |
| **What a device lacks, and an agent that gets it** | `program_lookup.rs` in `mehd` finds the programs, `meh-gateway/src/workflows/setting_up.rs` hands over what's missing |
| **Sending threads** | `meh-gateway/src/components/exports.rs` and its folder |
| **Its server, and trying one** | `mehd/src/local_device/extensions.rs`, `local_device/extension_trials.rs` |
| **Live screens** | `crates/meh-screens`: `host` speaks to the program, `viewer` is what every app uses |
| **Cards in the conversation** | `crates/meh-cards`: `card_meta.rs` checks what a tool said. `mehd/src/mcp_proxy/result_card.rs` reads its files. `web/conversation/src/cards/` draws them |
| **Running its views, and what a click does** | `meh-gateway/src/workflows/views/` |
| **Asking for them** | `meh-client/src/views` |
| **Showing them** | `meh-app/src/cards/panel.rs`, `panel/actions.rs`, `panel/view.rs`, `panel/extension_pages.rs` |
| **Showing its HTML** | `meh-client/src/html_page.rs` reads what a page asks for, for every app. `web/conversation/src/frame/` has the closed frame, and `bridge.ts`, which connects `meh` in it |

**Something meh can do for extensions is a crate of its own,** as `meh-screens` is. It has the rules and what's said to the
program, so an extension brings only what's particular to it, and no app or runner decides any of it again.

A thread's servers are worked out from the settings at each call, so nothing is registered and removing one works at
once. An agent gets new tools only when it starts again, which [costs its cache](terms.md#the-cache).

## Live screens

Something that sends pictures and takes clicks and keys, on the thread's device. meh knows nothing of browsers or phones:
a new kind must not need a change to it.

- **It never comes to the front by itself.** Leaving it or hiding the side panel doesn't close it, since an agent may be using it.
- **The size stays the agent's.** Looking must not change the page under it.
- **Frames are sent only while somebody looks.** Still pictures wait for the last one to arrive; H.264 video streams continuously.
- **A phone or browser is the thread's own,** never yours, and goes with it. Memory is what runs out, so none starts until an
  agent opens one, and it's off once nobody uses it.
- **A browser starts empty.** Chrome's sandbox stays on. It needs
  `--password-store=basic`, or it waits forever for a desktop to unlock.
- **Only you copy to your clipboard.** A page or an agent can't.
- **`page_open` stays apart.** It shows you a page. A live screen is what the agent uses.

On a Mac, the engine runs in Wasmtime's interpreter, because the hardened runtime may refuse compiled WebAssembly.
