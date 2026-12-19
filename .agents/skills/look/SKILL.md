---
name: look
description: Opens a throwaway copy of the meh desktop app on a hidden display, uses it by clicking things by name, and takes screenshots. Use when asked to check the UI, screenshot the app, QA a screen, try something in the app, reproduce a UI bug, or ask whether a screen looks right, and after changing what people see in crates/meh-app or web/conversation, before calling it done.
---

# Look at the app

Tests don't see a screen. Open the app, use it the way someone new would, and read the
pictures. Do it before saying a change to a screen is done.

## Open it, use it, close it

```sh
./dev look start                 # as someone new sees it, from the welcome on
./dev look start --ready         # set up, with a project called calc
./dev look start --ready --projects customer-portal-frontend,api   # and more projects
./dev look start --ready --many 100   # and 100 more devices, profiles and projects, which only the app knows
./dev look start --wsl Ubuntu,Debian   # as on Windows, with these systems in WSL and our own window buttons
./dev look start --ready --github   # calc is on a pretend GitHub, for signing in and pull requests
./dev look start --ready --connectors   # the popular connectors answer. Notion says no, and Neon is down
./dev look start --ready --found linear,github   # what Claude Code already has set up. none for nothing
./dev look start --ready --found board,supabase  # what calc's own .mcp.json has. supabase only has that name
./dev look start --ssh forge     # and a device called forge, which SSH gets into
./dev look start --ready --reach anywhere   # its gateway is on Tailscale. Or itself, when nothing else can connect
./dev look start --ready --github --ssh forge --signed-in forge   # Claude works on forge too, with a model this device lacks
./dev look start --asks          # a build that asks about diagnostics, on the first question
./dev look do click:Message "type:Fix it" key:enter "wait:Fix it in place" shot:asks
./dev look see                   # what can be clicked now
./dev trace                      # what the app and mehd did, and how long it took
./dev look stop
```

- `./dev look` alone lists every option and step.
- `start` builds first, and replaces the one that's open. Run it again after each change.
- `do` prints the path of each picture, and always takes one at the end:
  `target/look/now.png`. **Read the pictures.** That a step worked doesn't mean it looks right.
- Look at a screen in the states people meet it in, such as empty, full, failed and offline, before you call it done.
- Click by name, not by position: `click:Continue`. It waits until that's there, scrolls to
  it when it's further down, and each step waits until the screen is still. Give several
  steps to one `do`.
- It has a folder, port, name and agents of its own, so it leaves the user's own meh and accounts
  alone, and its requests to the internet fail. It costs nothing, and needs no password or special
  rights. Its traces go to `sentry local` on this computer.
- A web page never opens. `do` says which one would have.
- With `--github`, `acme/skills`, `acme/runbooks` and `dana/dotfiles` can be added under Settings > Skills. The last has no
  skills. One skill of the first changes once you sign in to GitHub. `acme/monorepo` is too big, and `acme/slow` takes
  8 seconds to download.
- `$` and `/` list the skills that are on, and two of the project's own, `changelog` and `pr-writer`. Claude opens the one
  a message starts with, and Codex says which it uses. Both are in the work behind the answer.
- With `--github`, `LOOK_REPOS=130` gives the pretend account that many more repositories, and `LOOK_GITHUB=down` makes
  its lists fail.
- Agents are up to date. For one that isn't, start it with `MEH_PRETEND_NEWEST_AGENT=9.0.0`. **Update now** says why it can't.
- `LOOK_LACKS=fable,haiku` leaves out some of Claude's models on this device. `LOOK_LACKS=all` is an agent that hasn't listed any.
- With `--connectors`, each sign-in is another case: Sentry never says who you are, Cloudflare lets you do a lot,
  Atlassian's sign-in expires within minutes, and Supabase can't end one when you sign out.
- `tickets` is a command you can add as a connector. `tickets --broken` stops as it starts and prints why, with its
  `TICKETS_KEY`, and `tickets --broken forge` only does on the device called forge.
  `tickets --many` has 86 tools, `tickets --lots` has 1,007, `tickets --none` has none, and `tickets --long` has very long and odd ones.
- With `--connectors`, the services' websites have made-up icons: Supabase's takes 3 seconds, Atlassian, Neon and DeepWiki
  have none to show, and Context7's and Playwright's would vanish in light and in dark. `LOOK_ICONS=<folder>` uses your own
  pictures instead, named by host, such as `linear.app.png`. To see many connectors, add one and start with `--many 20`.
- The device shows how busy this computer really is. For another load, start it with `MEH_PRETEND_LOAD` set to a
  `Load` from `crates/meh-link/src/load.rs`, as JSON.

What you type decides what the pretend agents do:

| Message has | You get |
| --- | --- |
| none of these | Claude asks a question, then edits a file. Codex and Antigravity only edit |
| `quick` | One sentence |
| `long` | Headings, lists, code and a table, enough to scroll |
| `huge` | Hundreds of steps and 60 pictures, for how fast it opens. From Claude only |
| `slow` | A thread that keeps running. What you say meanwhile is queued |
| `meanwhile` | A question, and work that goes on while you haven't answered. From Claude only |
| `wait` | A thread that waits 40 minutes for something. `wait short` takes 6 seconds, and then has nothing for you |
| `rounds` | A thread that goes on by itself until it has no turns left and waits for you, after 20 seconds. Then its subthread writes to it. From Claude only |
| `later` | A thread that carries on by itself in 40 minutes, as Claude can plan with its own tools. `later short` takes 6 seconds. From Claude only |
| `background` | A thread whose tests run on in the background for 10 minutes, and print something every second or so. `background short` takes 6 seconds, and then goes on. From Claude only |
| `reply` | A reply, with the work behind it. From Claude only |
| `pull` | A pull request, with checks that take 15 seconds. `pull draft` makes it a draft, and one of the checks fails with `pull red`. Needs `--github`, and to be signed in there. From Claude only |
| `split` | Three subthreads: one that keeps running, one that finishes and one that asks. From Claude only |
| `elsewhere office` | A subthread on the device called office. Nobody is signed in on one you add with `--ssh`, so it asks for that. Needs `--github`, so that calc can go there. From Claude only |
| `nest` | Two subthreads: one that finishes after it starts the three of `split`, and one that keeps running. From Claude only |
| `pictures` | Seven pictures in one turn. From Claude only |
| `links` | Links to files: with a line, with a full path, and some that shouldn't open. From Claude only |
| `show` | A table, a drawing and a page, for the side panel's tabs. From Claude only |
| `connector` | A connector's app, which calls its tool and asks to open a link. Only with `./dev ios look`. From Claude only |
| `connector 40` | 40 calls of the tickets connector's tools, and every sixth fails. Add it first, as **Add your own** with `tickets`. From Claude only |
| `wide` | A page wider than a phone, with a button that makes it taller. From Claude only |
| `escape` | A page that tries every way out of its frame and says which worked. `escape 8000 9000` sends to those TCP and UDP ports. From Claude only |
| `browser` | A page open in the browser extension, with a form. Needs `--browser`, and `@playwright/mcp` in npm's cache. Add the extension first. From Claude only |
| `offer` | A question if the task gets its own thread. From Claude only |
| `suggest` | A plan, and a card with two suggested threads. From Claude only |
| `panel` | The example extension that shows coverage, tried beside the thread, and what trying it said. `panel leftovers` tries another. `panel tools` brings a program with a tool for the agent, which asks first. From Claude only |
| `tools` | Which MCP servers the agent was started with. `tools call` also calls the one of `panel tools`. From Claude only |
| `fail` | A turn that fails |
| `low` | An account with 9% of a limit left. From Claude only |
| `out` | One with nothing left, and a thread that waits for more. From Claude and Antigravity |

With several signed in, any may be the one a new thread starts with. `--agents claude`
decides it. `--agents antigravity` is there too, but only when you ask for it. In its sign-in, the
code `wrong` is refused, and Agent Platform only knows the project `acme-1`.

## The conversation page alone

For a change to `web/conversation`, this takes a picture of every state of a thread, light and
dark, wide and narrow. Run it in that folder:

```sh
npm run build
node --experimental-strip-types test/browser/shots.ts                      # all, in dist/shots
node --experimental-strip-types test/browser/shots.ts dist/shots question  # one state
```

The folder comes first, then the state. Then look at it in the app too: what's around the page
isn't in these pictures.

## Before calling a screen done

Go through every row the change could touch. Each one is here because a screen that had
been called done got it wrong.

| Look at it | With | Ask |
| --- | --- | --- |
| As someone new | `start` | Does it say what to do next, and where to get what it asks for? |
| With one agent, then another | `--agents claude`, `--agents codex`, `--agents antigravity` | Does it ask for the one you don't use? |
| With none | `--agents none` | Is there a way on? |
| Tall | `--size 1500x1300` | Is everything stuck at the top, with nothing below? |
| Small | `--size 700x560` | Is anything cut off or on top of something else? |
| Light and dark | `--look light` | Can you read it all? |
| By day and at night | `TZ=Asia/Tokyo ./dev look start`, or another place where it's that time | Does the sun fit where the moon did? |
| Empty, full and long | first thread, several, `long` | Does it still line up? |
| With a hundred of each | `--ready --many 100` | Can you find one without scrolling? |
| Running, failed, waiting for you | `slow`, `fail`, any message | Can you tell which is which? |
| Closed and opened again | `reopen` | Are you back where you were? |
| By keyboard | `key:tab`, `key:enter`, `key:esc` | Can you see where you are? |

Then say which rows you looked at, and which you didn't.

## The Windows app

This is the Linux app. The Windows one can't be used from here, so say it wasn't checked.
`./dev run windows` opens it on the user's desktop: ask first. What differs there:

- The first step also lists WSL systems.
- The conversation is a window of its own over the app, so menus have to be cut out of it.
- Icons are found another way, and screens are often scaled.

## When it's slow, or does the wrong thing

`./dev trace` lists what happened since, one line each. `./dev trace thread/send` shows one from the click to
the last program that ran, with what each step took and logged. It still works after `stop`. Look there before
reading code or taking more pictures.

## When it doesn't work

| It says | Do |
| --- | --- |
| `nothing is called …` | Use a name from the list it gives. If it can be clicked and isn't in the list, give it one with `.named()` from `crates/meh-app/src/names.rs` |
| `3 are called …` | Type more of the name, or `Remove#2` |
| `the app closed` | Read the end of the log it prints |
| nothing, but the picture is of the screen before | `wait:` for something on the new screen before `shot:` |
| nothing, but a field didn't save when you left it | Use `key:enter`. The hidden display has no window manager, so the app never hears that the field lost the keyboard |
| `run ./dev setup first` | Ask the user to run `./dev setup`. It needs their password |
