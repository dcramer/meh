# Docs on meh.tools: the plan

Turn [meh overview](https://claude.ai/artifact/CZegTt5Hr3facq1VAnPtXH), the design notes, into
docs at `meh.tools/docs`. They define the parts meh is made of and explain how each one works. How
to use meh is a small part of it, about a tenth.

The notes argue for a design that didn't exist. The docs explain a program that does. So the
notes give the structure, the words and the reasons, and the code gives the facts. Where they
differ, the code is right.

## Who it's for

1. **Someone who wants to know how it works:** to trust it, to run it on more than one computer, or
   to build on it. Most pages are for them.
2. **Someone setting it up.** Three pages, and a few lines at the end of a component's page.

People working on meh itself stay in this repo: the README, [motion.md](motion.md) and
[v1.md](v1.md).

## The pages

23 pages in six groups. Each part of meh has one page that defines it, and other pages link there
instead of explaining it again.

"Notes" is the part of the artifact a page starts from. "Check against" is where the facts are.

### Start

| Page | Defines | Notes | Check against |
| --- | --- | --- | --- |
| **What meh is** `/docs` | The parts, the words, and one message from end to end | Overview, Words; One message, end to end | `mehd/src/lib.rs`, `v1.md` |

### Components

| Page | Defines | Notes | Check against |
| --- | --- | --- | --- |
| **Gateway** `/docs/gateway` | The one part that listens: who gets in, what's shared, how things are passed on | Computers, gateways and apps | `mehd/src/gateway`, `moving.rs` |
| **Worker** `/docs/worker` | What runs threads: its link, its log, how a message becomes a turn | Computers, gateways and apps | `mehd/src/worker.rs`, `desk.rs`, `link.rs` |
| **App** `/docs/app` | What an app knows and keeps, its two streams, how it draws what workers send | How it looks | `meh-client/src`, `meh-app/src` |
| **mehd** `/docs/mehd` | The program with both roles: what's installed, the service, updates | Installing mehd | `mehd/src/daemon.rs`, `install.rs`, `service.rs`, `update.rs` |
| **Agent adapters** `/docs/adapters` | How Claude Code and Codex are run and translated, and what each can't do | Adapters | `mehd/src/adapter`, `agents/claude.mjs` |
| **Agent tools** `/docs/agent-tools` | What an agent can ask of meh, and how meh knows which thread is asking | Tools for agents | `mehd/src/tools.rs`, `door.rs` |
| **MCP proxy** `/docs/mcp` | What stands between agents and a project's MCP servers | The conversation and inline apps | `mehd/src/proxy.rs` |
| **Conversation** `/docs/conversation` | The page that draws a thread, and how apps inside it are kept apart | The conversation and inline apps | `web/conversation/src`, `meh-proto/src/content.rs` |

### What they work with

| Page | Defines | Notes | Check against |
| --- | --- | --- | --- |
| **Threads** `/docs/threads` | Events, states, questions, limits, subthreads | 2, 3 and 4 | `meh-proto/src/event.rs`, `thread.rs` |
| **Worktrees** `/docs/worktrees` | Where an agent works, when a thread is archived, when its folder goes | 5 | `mehd/src/worktree.rs`, `janitor.rs` |
| **Projects** `/docs/projects` | What a project holds, its setup, reminders and limits | 8 | `meh-link/src/shared.rs` |
| **Profiles** `/docs/profiles` | Accounts, where each kind of sign-in is kept, models, how much is left | 7, 8, Limits and quotas | `meh-proto/src/profile.rs`, `mehd/src/secrets.rs` |
| **Pull requests** `/docs/pull-requests` | How meh follows one, and when it wakes the thread | 5, GitHub | `mehd/src/prs.rs`, `github.rs` |

### How they connect

| Page | Defines | Notes | Check against |
| --- | --- | --- | --- |
| **Pairing** `/docs/pairing` | Keys, codes, certificates and tokens | Security | `meh-link/src/pairing.rs`, `tls.rs`, `keys.rs` |
| **Shared state** `/docs/shared-state` | Signed changes, and which one wins | Computers, gateways and apps | `meh-link/src/shared.rs`, `meh-proto/src/hlc.rs` |
| **Where a thread runs** `/docs/placement` | Tags, reserved computers, and how a worker is picked | 6, with Where a thread runs | `meh-link/src/place.rs`, `mehd/src/tags.rs` |
| **Security** `/docs/security` | What an agent can reach, what each part trusts, where keys are | Security | `v1.md`, and the three above |

### Using meh

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **Set up** `/docs/setup` | How do I get from nothing to a first thread? | Using meh, 1 | `meh-client/src/setup.rs`, `wsl.rs`, `scripts/install.sh` |
| **The meh command** `/docs/command` | What are all the commands? | | `mehd/src/cli.rs` |
| **When something's wrong** `/docs/trouble` | It doesn't connect, start or sign in. Now what? | | `mehd/src/doctor.rs` |

### Reference

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **The gateway's API** `/docs/api` | How do I write my own client? | | `meh-link/src/api.rs` |
| **Logs and reports** `/docs/logs` | What's logged, what's sent, and to whom? | | [telemetry.md](telemetry.md), without the parts for working on meh |

### Worker or computer

The docs say **worker**, as the code and the API do. It's a role, like gateway, and one computer can
have both. The app's settings say "computer", because there you're looking at the machine. The
pages on both say so once.

## What a page looks like

"Gateway" and "Worker" are the examples.

1. **What it is,** in one short paragraph.
2. **What it's responsible for,** and what it isn't. A table.
3. **How it works.** Most of the page. One short section for each thing it does, with the reason
   where it isn't obvious. A drawing, if that says it better than words.
4. **When it stops,** and what survives.
5. **What it keeps on disk.**
6. **Setting it up,** in a few lines.

The voice is the app's: plain and brief. The dry lines stay on the landing page. Rule numbers
such as `GW5` don't go in the docs.

The artifact's mocks don't come along. They show what was planned. Screenshots of the real app go
in "Set up", with a made-up project. These drawings are worth making again:

| Drawing | Page |
| --- | --- |
| How the parts fit together (made) | What meh is |
| What's inside a worker (made) | Worker |
| A thread from start to cleanup | Worktrees |
| How a thread gets its worker | Where a thread runs |

## What stays behind

| In the notes | Why |
| --- | --- |
| Plans: decided, open, risks, order of work, ideas | A record of the design, not help |
| meh and other tools | It says meh doesn't exist yet, and the others change every week |
| Type, colours and status marks | For people working on meh. Only the marks' meaning goes in "App" |
| Plugins in WebAssembly, sandbox, search, Pi, phone, a second gateway | Not built. "What meh is" says so in one short list. Security says it about the sandbox |

## Where the notes are wrong now

Copied as they are, these would mislead people. The first two matter most.

| The notes say | What's true |
| --- | --- |
| A gateway never holds API keys, and MCP secrets stay on the thread's computer | The gateway keeps API keys, MCP servers' secrets and ChatGPT sign-ins, and lends them out. Claude and GitHub sign-ins stay on each computer |
| Nothing is built yet | v1 is done. There's no public release yet |
| Running agents on this computer isn't offered on Windows | The Windows app installs mehd into WSL by itself |
| A profile has to be signed in on each computer | Only with Claude's or Codex's own sign-in. API keys and "Sign in with ChatGPT" are set up once |
| ⌘↵ sends | Enter sends. Shift+Enter or ⌘↵ makes a new line |
| Several gateways, all equal | One. Another computer can take over from it |
| A gateway can have "Runs threads" off | There's no such switch. A computer can only be reserved for some profiles |
| A second install is noticed, even by another user | Only your own |
| An API key's profile shows its organization | Only the key's last characters |
| On Tailscale, a real `ts.net` certificate can be used | The gateway always makes its own |
| The gateway issues a thread's token | The computer that runs the thread makes it |
| Panels are WebAssembly plugins | They're built in, in Rust |
| Agents have `thread_search`, and `thread_send` can steer | Neither exists. `thread_wait` has no `until` |
| GitHub webhooks can make updates instant | There are none. meh asks GitHub |

## How it's built

[Starlight](https://starlight.astro.build) on Astro, in `web/site`. It gives the sidebar, search,
"On this page", dark and light, and a phone layout, and its pages are Markdown. Search runs in the
browser, so there's still no server.

What it costs, next to the single page there was:

- `node_modules` is about 330 MB instead of 75, for whoever works on the site.
- Astro 7 needs Node 22.23.4 or newer. With Volta, the site's `package.json` picks one by itself.
- Built files are in `/_astro` instead of `/assets`, which the caching rule in `vercel.json`
  follows.

Pages live in `web/site/src/content/docs/docs/`. The second `docs` is what puts them under
`/docs`.

**Keeping it true.** A test fails when a command in `cli.rs` or a tool in `tools.rs` isn't on its
page. The build fails on a broken link between pages. Everything else is up to whoever changes
the behaviour, so the README says to change the page along with it.

## Order of work

Each step can be merged by itself.

- [x] **1. The frame.** Starlight, meh's look, the sidebar, "What meh is", the API, and the two
  examples: Gateway and Worker.
- [ ] **2. The other components.** Six pages.
- [ ] **3. What they work with, and how they connect.** Nine pages. Security is written last, from
  the others.
- [ ] **4. Using meh and the rest of Reference.** Four pages, with screenshots, and the test.
- [ ] **5. Open the door.** "Docs" on the landing page, links from the app where people get stuck
  (setup, WSL, a computer that's offline), and the README. Set `site` in `astro.config.mjs` and
  take `noindex` out.

Until step 5 the pages are reachable but nothing links to them, and they ask search engines to
stay away.

## The notes themselves

Comments in the code and `v1.md` point at the notes' rules about 400 times, by numbers such as
`GW29`. The artifact was shortened and renumbered after that code was started. Of the 159 rules
mentioned, 96 are gone from it, and some of the rest mean something else: `FN2` was about sending
review comments to the agent, and is now about archiving.

So the older version, the one the code means, is kept in [design.md](design.md). All 159 are in
it.

## Before it's public

- The repository is private and has no license. Until that changes, the docs can't send people to
  the source or call meh open source.
