# Docs on meh.tools: the plan

Turn [meh overview](https://claude.ai/artifact/CZegTt5Hr3facq1VAnPtXH), the design notes, into
docs at `meh.tools/docs`. Nothing here is built yet.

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

Five groups, 22 pages. The sidebar shows all of it, one level deep. Every component has one page
that explains it, and other pages link there instead of explaining it again.

"Notes" is the part of the artifact a page starts from. "Check against" is where the facts are.

### Start

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **What meh is** `/docs` | What is this, what are its words, what doesn't it do yet? | Overview, Words, Principles | `README.md`, `v1.md` |
| **Set up** `/docs/setup` | How do I get from nothing to a first thread? On this computer, another one, or WSL | Using meh, 1 | `meh-client/src/setup.rs`, `wsl.rs`, `scripts/install.sh` |

### Threads

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **Threads** `/docs/threads` | How do I start, follow and redirect one? What are subthreads? | 2 and 3 | `meh-client/src/compose.rs`, `sidebar.rs` |
| **When a thread needs you** `/docs/questions` | Why did it stop, and how do I answer? What happens at a limit? | 4 | `mehd/src/worker.rs` |
| **Pull requests** `/docs/pull-requests` | How does work get reviewed, fixed and merged? | 5, GitHub | `mehd/src/prs.rs`, `github.rs` |
| **Archiving** `/docs/archiving` | Where did my thread go, and is anything lost? | 5 | `mehd/src/janitor.rs`, `worktree.rs` |
| **The app** `/docs/app` | Sidebar, jump, side panel, shortcuts | 3, How it looks | `meh-app/src/main.rs`, `mehd/src/panels` |

### Your setup

In the order you meet them. They cover Settings, apart from General, which is in The app, and
GitHub, which is in Pull requests.

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **Projects** `/docs/projects` | Defaults, setup scripts, reminders, limits on subthreads | 8 | `meh-link/src/shared.rs`, `meh-app/src/settings.rs` |
| **Profiles** `/docs/profiles` | Accounts, signing in, API keys, models, how much is left | 7, 8, Limits and quotas | `meh-app/src/profile.rs`, `mehd/src/gateway/chatgpt.rs` |
| **Computers** `/docs/computers` | Adding one, tags, choosing where a thread runs, reserving one | 6, with Where a thread runs | `meh-link/src/place.rs`, `mehd/src/tags.rs` |
| **The gateway** `/docs/gateway` | What it does, reaching it, when it's down, moving it | Computers, gateways and apps | `mehd/src/gateway`, `moving.rs` |
| **Claude Code and Codex** `/docs/agents` | What each can and can't do in meh | Adapters | `mehd/src/adapter` |
| **MCP servers** `/docs/mcp` | Adding one, its secrets, apps in the conversation | The conversation and inline apps | `mehd/src/proxy.rs` |

### How it works

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **The parts** `/docs/how-it-works` | What are the gateway, computers and apps, what does each hold, and what happens to one message? | Computers, gateways and apps; One message, end to end | `mehd/src/link.rs`, `meh-link/src` |
| **mehd** `/docs/mehd` | What's installed, where, how it updates, how to remove it | Installing mehd | `mehd/src/install.rs`, `service.rs`, `update.rs` |
| **The conversation** `/docs/conversation` | How is it drawn, and what keeps an app inside it from doing harm? | The conversation and inline apps | `web/conversation/src`, `meh-proto/src/content.rs` |
| **Security** `/docs/security` | What can an agent do, who can connect, where are my keys? | Security | `v1.md`, `meh-link/src/tls.rs`, `pairing.rs` |

### Reference

| Page | Answers | Notes | Check against |
| --- | --- | --- | --- |
| **The meh command** `/docs/command` | Every command, for you and for agents | | `mehd/src/cli.rs` |
| **Tools for agents** `/docs/agent-tools` | What can an agent ask of meh? | Tools for agents | `mehd/src/tools.rs` |
| **The gateway's API** `/docs/api` | How do I write my own client? | | [api.md](api.md) moves here |
| **Logs and reports** `/docs/logs` | What's logged, what's sent, and to whom | | [telemetry.md](telemetry.md), without the parts for working on meh |
| **When something's wrong** `/docs/trouble` | It doesn't connect, start or sign in. Now what? | | `mehd/src/doctor.rs` |

### Where each component is explained

| Component | Its page | Also comes up in |
| --- | --- | --- |
| Threads and worktrees | Threads | Archiving, Tools for agents |
| Apps | The app | The parts, The conversation |
| Gateway | The gateway | The parts, Security, The gateway's API |
| Computers, and mehd on them | Computers to use them, mehd for what's installed | The parts |
| Agents and their adapters | Claude Code and Codex | Profiles |
| Profiles and sign-ins | Profiles | Security |
| Conversation and inline apps | The conversation | MCP servers |
| Side-panel tools | The app | |

## What a page looks like

1. The answer in one or two sentences, before anything else.
2. What to do, in steps, with a screenshot where the app is involved.
3. What to know: the rules, defaults and limits, as short sections or a table.
4. Links to at most three other pages.

The voice is the app's: plain and brief. The dry lines stay on the landing page. Rule numbers
such as `GW5` don't go in the docs.

The artifact's mocks don't come along. They show what was planned, so pages use screenshots of
the real app with a made-up project instead. Four drawings are worth making again:

| Drawing | Page |
| --- | --- |
| How the parts fit together | What meh is, and The parts |
| A thread from start to cleanup | Archiving |
| How a thread gets its computer | Computers |
| The path of one message | The parts |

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

It was tried in a scratch copy with the real landing page and `api.md`:

- The landing page came out the same, pixel for pixel, at 1280 by 800.
- The docs took meh's fonts and colours from one small stylesheet. The colours still need work,
  most of all code on a light background.
- A build with four pages takes 4 seconds.

What it costs:

- `index.html` becomes `src/pages/index.astro`.
- Built files move from `/assets` to `/_astro`, so the caching rule in `vercel.json` has to follow.
- `node_modules` grows from about 75 MB to 330 MB, for whoever works on the site.
- Astro 7 needs Node 22.23.4 or newer. The README says 22.

Writing our own with Vite would keep it smaller, but then search, phone navigation and
accessibility are ours to build and look after.

Pages live in `web/site/src/content/docs/docs/`. The second `docs` is what puts them under
`/docs`.

**Keeping it true.** A test fails when a command in `cli.rs` or a tool in `tools.rs` isn't on its
page. The build fails on a broken link between pages. Everything else is up to whoever changes
the behaviour, so the README says to change the page along with it.

## Order of work

Each step can be merged by itself.

- [ ] **1. The frame.** Starlight, meh's look, the sidebar, "What meh is", and `api.md` moved over
  with its links. This settles the look before there's much to change.
- [ ] **2. Start and Threads.** Set up, then the five pages on threads, with the first screenshots
  and drawings.
- [ ] **3. Your setup.** Six pages.
- [ ] **4. How it works.** Four pages. Security is written first, straight from the code.
- [ ] **5. Open the door.** "Docs" on the landing page, links from the app where people get stuck
  (setup, WSL, a computer that's offline), and the README.
- [ ] **6. The rest of Reference.** Four pages and the test.

Until step 5 the pages are reachable but nothing links to them, and they ask search engines to
stay away.

## The notes themselves

Comments in the code and `v1.md` point at the notes' rules about 400 times, by numbers such as
`GW29`.
The artifact was shortened and renumbered after that code was started. Of the
159 rules mentioned, 96 are gone from it, and some of the rest mean something else: `FN2` was
about sending review comments to the agent, and is now about archiving.

So keep the older version, the one the code means, as `docs/design.md`, and point the README and
`v1.md` there. All 159 are in it. A copy from the night of 14 December is in the transcript of
the session that built v1.

## Before it's public

- The repository is private and has no license. Until that changes, the docs can't send people to
  the source or call meh open source.
