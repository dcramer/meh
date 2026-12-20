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
./dev look do click:Message "type:Fix it" key:enter "wait:Fix it in place" shot:asks
./dev look see                   # what can be clicked now
./dev trace                      # what the app and mehd did, and how long it took
./dev look stop
```

- `./dev look` alone lists every option and step: other projects, GitHub, connectors, devices over SSH, WSL, a hundred of each.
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

What you type decides what the pretend agents do. Any message gets a question and then an edit. `quick`, `long`, `slow`, `fail`
and `wait` do what they say, and `pull` opens a pull request. **[pretend.md](pretend.md) has the rest:** subthreads, suggestions,
connectors, limits, extensions, and which pretend service fails how. Read it when you need a state that isn't here.

## The conversation page alone

For a change to `web/conversation`, this takes a picture of every state of a thread, light and
dark, wide and narrow. Run it in that folder:

```sh
npm run build
node --experimental-strip-types test/browser/shots.ts                      # all, in dist/shots
node --experimental-strip-types test/browser/shots.ts dist/shots question  # one state
```

Then look at it in the app too: what's around the page isn't in these pictures.

## Before calling a screen done

Go through every row the change could touch.

| Look at it | With | Ask |
| --- | --- | --- |
| As someone new | `start` | Does it say what to do next, and where to get what it asks for? |
| With one agent, then another | `--agents claude`, `--agents codex`, `--agents antigravity` | Does it ask for the one you don't use? |
| With none | `--agents none` | Is there a way on? |
| Tall | `--size 1500x1300` | Is everything stuck at the top, with nothing below? |
| Small | `--size 700x560` | Is anything cut off or on top of something else? |
| Light and dark | `--theme meh_light`, `--theme dracula` | Can you read it all? |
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

`./dev trace` lists what happened since, one line each. `./dev trace SendMessage` shows one from the click to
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
