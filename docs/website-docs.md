# Docs on meh.tools: the plan

Turn [meh overview](https://claude.ai/artifact/CZegTt5Hr3facq1VAnPtXH), the design notes, into
docs at `meh.tools/docs`. They're mostly about how each system works, and how to use it.

The notes argue for a design that didn't exist. The docs explain a program that does. So the
notes give the structure, the words and the reasons, and the code gives the facts. Where they
differ, the code is right.

## Who it's for

1. **Someone running agents with meh.** They want to set it up, use it, and know what it does
   to their computers. Most pages are for them.
2. **Someone deciding whether to trust it, or building on it.** They want how it works,
   security, the API and the tools.

People working on meh itself stay in this repo: the README, [motion.md](motion.md) and
[v1.md](v1.md).

## The pages

One page for each system, 22 in all, in six groups. A page says how to use the system and how it
works, so nobody has to look in two places. Other pages link to it instead of explaining it
again.

"Notes" is the part of the artifact a page starts from. "Check against" is where the facts are.

### Start

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **What meh is** `/docs` | What is this, what are its words, what doesn't it do yet? | Overview, Words, Principles | `README.md`, `v1.md` |
| **Set up** `/docs/setup` | How do I get from nothing to a first thread? On this computer, another one, or WSL | Using meh, 1 | `meh-client/src/setup.rs`, `wsl.rs`, `scripts/install.sh` |
| **How it fits together** `/docs/how-it-works` | What does each part hold, and what happens to one message? | Computers, gateways and apps; One message, end to end | `mehd/src/link.rs`, `meh-link/src` |

### Threads

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **Threads** `/docs/threads` | How do I start, follow and redirect one? What are subthreads? | 2 and 3 | `meh-client/src/compose.rs`, `sidebar.rs` |
| **When a thread needs you** `/docs/questions` | Why did it stop, and how do I answer? What happens at a limit? | 4 | `mehd/src/worker.rs` |
| **Pull requests** `/docs/pull-requests` | How does work get reviewed, fixed and merged? | 5, GitHub | `mehd/src/prs.rs`, `github.rs` |
| **Worktrees and archiving** `/docs/archiving` | Where does an agent work, where did my thread go, and is anything lost? | 5 | `mehd/src/janitor.rs`, `worktree.rs` |
| **Projects** `/docs/projects` | Defaults, setup scripts, reminders, limits on subthreads | 8 | `meh-link/src/shared.rs`, `meh-app/src/settings.rs` |

### Agents

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **Claude Code and Codex** `/docs/agents` | How does meh run them, and what can't they do in it? | Adapters | `mehd/src/adapter` |
| **Profiles** `/docs/profiles` | Accounts, signing in, API keys, models, how much is left | 7, 8, Limits and quotas | `meh-app/src/profile.rs`, `mehd/src/gateway/chatgpt.rs` |
| **Tools for agents** `/docs/agent-tools` | What can an agent ask of meh? | Tools for agents | `mehd/src/tools.rs` |
| **MCP servers** `/docs/mcp` | Adding one, its secrets, apps in the conversation | The conversation and inline apps | `mehd/src/proxy.rs` |

### Computers

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **The gateway** `/docs/gateway` | What it does, what it keeps, reaching it, when it's down, moving it | Computers, gateways and apps | `mehd/src/gateway`, `moving.rs` |
| **Computers** `/docs/computers` | Adding one, tags, how a thread gets its computer, reserving one | 6, with Where a thread runs | `meh-link/src/place.rs`, `mehd/src/tags.rs` |
| **mehd** `/docs/mehd` | What's installed, where, how it updates, how to remove it | Installing mehd | `mehd/src/install.rs`, `service.rs`, `update.rs` |
| **Security** `/docs/security` | What can an agent do, who can connect, where are my keys? | Security | `v1.md`, `meh-link/src/tls.rs`, `pairing.rs` |

### The app

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **The app** `/docs/app` | Sidebar, jump, side panel, notifications, shortcuts | 3, How it looks | `meh-app/src/main.rs`, `mehd/src/panels` |
| **The conversation** `/docs/conversation` | What does it show, how is it drawn, and what keeps an app inside it from doing harm? | The conversation and inline apps | `web/conversation/src`, `meh-proto/src/content.rs` |

### Reference

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **The meh command** `/docs/command` | Every command, for you and for agents | | `mehd/src/cli.rs` |
| **The gateway's API** `/docs/api` | How do I write my own client? | | `meh-link/src/api.rs` |
| **Logs and reports** `/docs/logs` | What's logged, what's sent, and to whom | | [telemetry.md](telemetry.md), without the parts for working on meh |
| **When something's wrong** `/docs/trouble` | It doesn't connect, start or sign in. Now what? | | `mehd/src/doctor.rs` |

## What a page looks like

1. **What it is,** in one or two sentences, before anything else.
2. **Use it.** What to do, in steps, with a screenshot where the app is involved.
3. **How it works.** What happens underneath, and why it's done that way. A drawing if there's
   more than one computer in it.
4. **Good to know.** Defaults and limits, as a table.

"The gateway" is the example. Reference pages only have to be complete and easy to search.

The voice is the app's: plain and brief. The dry lines stay on the landing page. Rule numbers
such as `GW5` don't go in the docs.

The artifact's mocks don't come along. They show what was planned, so pages use screenshots of
the real app with a made-up project instead. Four drawings are worth making again:

| Drawing | Page |
| --- | --- |
| How the parts fit together | What meh is |
| A thread from start to cleanup | Worktrees and archiving |
| How a thread gets its computer | Computers |
| The path of one message | How it fits together |

## What stays behind

| In the notes | Why |
| --- | --- |
| Plans: decided, open, risks, order of work, ideas | A record of the design, not help |
| meh and other tools | It says meh doesn't exist yet, and the others change every week |
| Type, colours and status marks | For people working on meh. Only the marks' meaning goes in "The app" |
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

- [ ] **1. The frame.** Starlight, meh's look, the sidebar, "What meh is", the API, and The gateway
  as the example. This settles the look and the shape before there's much to change.
- [ ] **2. Start and Threads.** Seven pages, with the first screenshots.
- [ ] **3. Computers and Agents.** Seven pages. Security is written first, straight from the code.
- [ ] **4. The app.** Two pages.
- [ ] **5. Open the door.** "Docs" on the landing page, links from the app where people get stuck
  (setup, WSL, a computer that's offline), and the README. Set `site` in `astro.config.mjs` and
  take `noindex` out.
- [ ] **6. The rest of Reference.** Three pages and the test.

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
