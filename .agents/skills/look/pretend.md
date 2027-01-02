# What's pretend in mise look

What you type decides what the pretend agents do. Rows with * need Claude.

| Message has | You get |
| --- | --- |
| none of these | Claude asks a question, then edits a file. Codex and Antigravity only edit |
| `quick` | One sentence |
| `long` | Headings, lists, code and a table, enough to scroll |
| `huge` * | Hundreds of steps and 60 pictures, for how fast it opens. |
| `diffs` * | 45 changed files including a 10,000-line file with long lines, for Changes and Files at scale. |
| `slow` | A thread that keeps running. What you say meanwhile is queued |
| `meanwhile` * | A question, and 15 seconds of work before you see it. |
| `wait` | A thread that waits 40 minutes for something. `wait short` takes 6 seconds, and then has nothing for you |
| `rounds` * | A thread that goes on by itself for 9 turns, which takes 20 seconds. Then its subthread writes to it. |
| `later` * | A thread that carries on by itself in 40 minutes, as Claude can plan with its own tools. `later short` takes 6 seconds. |
| `background` * | A thread whose tests run on in the background for 10 minutes, and print something every second or so. `background log` has no description, and prints to a file. `background short` takes 6 seconds, and then goes on. `background until 7` goes on once there's a file called `7` in `target/ios-uitest/homes`. |
| `background workflow` * | A workflow that runs on after the turn: three steps, two agents at work, until you stop it |
| `reply` * | A reply, with the work behind it. |
| `pull` * | A pull request, with checks that take 15 seconds. `pull draft` makes it a draft, and one of the checks fails with `pull red`. `pull conflicts`, `pull review` (it can merge by itself), `pull behind`, `pull queue` and `pull drops` (out of the queue after 10 seconds) are how else it can be. `pull many` has ten checks, `pull approved` a review, and `pull comments` one that asks for changes, with comments. They go together, as `pull red many`. `pull 20` opens 20, all but the first from branches the agent pushed itself. One fails, and most are merged or closed after 25 seconds. Needs `--github`, and to be signed in there. |
| `split` * | Three subthreads: one that keeps running, one that finishes and one that asks. |
| `elsewhere office` * | A subthread on the device called office. Nobody is signed in on one you add with `--ssh`, so it asks for that. Needs `--github`, so that calc can go there. |
| `#checkout` * | A subthread tree of a project in full swing: some ask, some run with helpers, some are done and one failed. `#release`, `#search`, `#coupon` and the others in `scripts/look/storefront.mjs` go with it. |
| `#december` * | A long thread. Then say `#more`, and then `#rush` in it: plans, 32 finished subthreads with their steps, and three that run or ask. For the graph. |
| `nest` * | Two subthreads: one that finishes after it starts the three of `split`, and one that keeps running. |
| `pictures` * | Seven pictures it looks at in its steps, and then shows. `pictures 250` shows that many, for the side panel's list. |
| `links` * | Links to files: with a line, with a full path, a picture and a 60 MB build outside the worktree, and some that shouldn't open. With a thread's `meh://thread/` link in the message, one to that thread too. |
| `show` * | A table, a drawing and a page, for the side panel's tabs. |
| `mocks` * | A small page, a tall one, and a question about it. |
| `connector` * | A connector's app, which calls its tool and asks to open a link. Only with `mise ios look`. `connector of sentry` calls a tool of the extension's server. |
| `wants acme-skills:ship-it` * | An agent that asks for that skill, or for several, and shows what it was told. `tickets:skill://runbook/SKILL.md` is one that `tickets` doesn't list. |
| `wide` * | A page wider than a phone, with a button that makes it taller. |
| `escape` * | A page that tries every way out of its frame and says which worked. `escape 8000 9000` sends to those TCP and UDP ports. |
| `browser` * | A page open in the browser extension, with a form. `browser two` opens another, `browser shut` closes the first, `browser used` clicks around in it for 10 seconds, and `browser brief` closes its own after 15. Needs `--browser`. In `mise look`, add the extension first. |
| `phone` * | A simulated phone on, from the iOS Simulator extension. Needs `--simulator`. |
| `offer` * | A question if the task gets its own thread. |
| `secret` * | Claude asks for a key, and says how long the one you gave is. `secret 1` keeps it for a minute. |
| `suggest` * | A plan, and a card with two suggested threads. |
| `panel` * | The example extension that shows coverage, tried beside the thread, and what trying it said. `panel leftovers` tries another, and `panel progress` one that draws with HTML: `split` first, so it has threads to show. `panel hours` tries an account's page. `panel tools` brings a program with a tool for the agent, which asks first. |
| `tools` * | Which MCP servers the agent was started with. `tools call` also calls the one of `panel tools`. |
| `fail` | A turn that fails |
| `low` * | An account with 9% of a limit left. |
| `out` | One with nothing left, and a thread that waits for more. From Claude and Antigravity |

With several signed in, any may be the one a new thread starts with. `--agents claude`
decides it. `--agents antigravity` is there too, but only when you ask for it. In its sign-in, the
code `wrong` is refused, and Agent Platform only knows the project `acme-1`.

## Accounts, services and devices

- Settings > General > Habitat > Sandbox runs the agents in real sandboxes, with `--github` because they need a project
  that's there. Claude then wants a second sign-in, where the code `another` signs in someone else.
  `LOOK_NO_SANDBOXES=1` before `mise look start` makes a device that can't run any.
- With `--github`, `acme/skills`, `acme/runbooks` and `dana/dotfiles` can be added under Settings > Skills. The last has no
  skills, and `acme/tools` has two extensions too. Two skills of the first change once you sign in to GitHub. `acme/monorepo` is too big, and `acme/slow` takes
  8 seconds to download. The one in `acme/hidden` has files with hidden characters, one that's too long and one that isn't text.
- `$` and `/` list the skills that are on, and the project's own: `changelog` and `pr-writer`, and in one from `--projects web`
  also `web-style`. Claude opens the one a message starts with, and Codex says which it uses. Both are in the work behind
  the answer.
- With `--github`, `LOOK_REPOS=130` gives the pretend account that many more repositories, and `LOOK_GITHUB=down` makes
  its lists fail. Its sign-in is approved after 8 seconds: `LOOK_GITHUB=no` refuses it the first time, and
  `LOOK_GITHUB_LASTS=60` makes it expire after that many seconds, for good. `LOOK_GITHUB_APP=` is a build that can't sign in.
- Agents are up to date. For one that isn't, start it with `MEH_PRETEND_NEWEST_AGENT=9.0.0`. **Update now** says why it can't.
- `LOOK_LACKS=fable,haiku` leaves out some of Claude's models on this device. `LOOK_LACKS=all` is an agent that hasn't listed any.
- With `--connectors` and `--github`, add dibs, sign in, and use it in a project. Its panel beside a thread has a question for you. In `acme/skills`, dibs isn't on.
- With `--connectors`, each sign-in is another case: a Sentry connector never says who you are, Cloudflare lets you do a lot,
  Atlassian's sign-in expires within minutes, and Supabase can't end one when you sign out. Sentry is under Extensions.
  `LOOK_SENTRY_APP= mise look start --connectors` is a build that can't sign in to it.
  On its page, `acme` has projects, `acme-berlin` has 120 in another region and `acme-new` has none. `acme-closed` wants 2FA
  turned on, `acme-down` fails the first time, `acme-relay` has a DSN elsewhere, which is refused, `acme-refused` takes no
  threads, and `acme-slow` takes 5 seconds. For a new project, `acme` has several teams, `acme-teamless` has none, `acme-refused` doesn't
  let you, and with `lost` in its name the answer gets lost. `LOOK_SENTRY_LASTS=60` makes a sign-in expire after that many seconds.
  **Over time** has 90 made-up days in most of `acme`'s projects: Opus got slower and `cargo clippy` takes longer. `warehouse` is one
  where nothing changed, `emails` has 3 days, `landing-page` only a colleague's and a test, and `ios-app` nothing older than a month, with
  Haiku slower to start. What models did in `search` is only read in part, `gateway` is over its limit and `payments` is down. Threads
  you send there are in its lists.
  `LOOK_SENTRY_WHO=no` is a sign-in that doesn't say who it is.
- With `--connectors`, `artifact` makes one whose **Share publicly** signs in, publishes and unpublishes.
- `tickets` is a command you can add as a connector. `tickets --broken` stops as it starts and prints why, with its
  `TICKETS_KEY`, and `tickets --broken forge` only does on the device called forge.
  `tickets --many` has 86 tools, `tickets --lots` has 1,007, `tickets --none` has none, and `tickets --long` has very long and odd ones,
  and a skill that can't be read.
- With `--connectors`, the services' websites have made-up icons: Supabase's takes 3 seconds, Atlassian, Neon and DeepWiki
  have none to show, and Context7's and Cloudflare's would vanish in light and in dark. `LOOK_ICONS=<folder>` uses your own
  pictures instead, named by host, such as `linear.app.png`. To see many connectors, add one and start with `--many 20`.
- The device shows how busy this computer really is. For another load, start it with `MEH_PRETEND_LOAD` set to a
  `SystemLoad` from `crates/meh-link/src/system_load.rs`, as JSON.
