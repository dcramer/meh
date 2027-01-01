---
name: look
description: Open a throwaway copy of the meh desktop app on a hidden display, use it by clicking things by name, and take screenshots. Use before showing someone a mock or proposal for the UI, when asked to check, screenshot or QA it, try something in the app or reproduce a UI bug, and after changing what people see in crates/meh-app or web/conversation, before calling it done. Not for the iPhone app (ios).
---

# Look at the app

Tests don't see a screen. Open the app, use it the way someone new would, and read the pictures.

```sh
mise look start                 # as someone new sees it, from the welcome on
mise look start --ready         # set up, with a project called calc
mise look do click:Message "type:Fix it" key:enter "wait:Fix it in place" shot:asks
mise look see                   # what can be clicked now
mise trace                      # what the app and mehd did, and how long it took
mise look stop
```

- `mise look` alone lists every option and step.
- `start` builds first, and replaces the one that's open. Run it again after each change.
- `do` prints the path of each picture. **Read the pictures.** That a step worked doesn't mean it looks right.
- Click by name, not by position. Each step waits for its name and scrolls to it, so give several to one `do`.
- It's apart from the user's own meh and accounts, costs nothing, and can't reach the internet.

What you type decides what the pretend agents do. Any message gets a question from Claude and then an edit. `quick`, `long`, `slow`,
`fail` and `wait` do what they say. For another state, such as pull requests, subthreads, connectors, limits or a service that fails,
read [pretend.md](pretend.md).

## Show a proposal

For a screen that exists, don't draw a mock. Make the change on your branch, as rough as it can be, and show pictures of the app. Then
its words, states and everything around it are real. For the phones, `mise ios` and `mise android` take pictures too.

- Show it beside today's, with the states it changes.
- Each open question is a picture of each option, with the one you'd pick. What isn't worth a picture, decide yourself.
- A remark gets new pictures. Finish and land it once they pick.

Only something brand new, or several directions at once, is quicker as HTML. Start that from a picture of the app too.

## The conversation page alone

For a change to `web/conversation`, this takes a picture of every state of a thread, light and dark, wide and narrow. Run it in that
folder, then look at the page in the app too:

```sh
npm run build
node --experimental-strip-types test/browser/shots.ts                      # all, in dist/shots
node --experimental-strip-types test/browser/shots.ts dist/shots question  # one state
```

## Before calling a screen done

Screens that were called done had faults in these states. Go through each row your change could touch, and say which you looked at and
which you didn't.

| Look at it | With | Ask |
| --- | --- | --- |
| As someone new | `start` | Does it say what to do next, and where to get what it asks for? |
| With one agent, then another | `--agents claude`, `--agents codex`, `--agents antigravity` | Does it ask for the one you don't use? |
| With none | `--agents none` | Is there a way on? |
| Tall | `--size 1500x1300` | Is everything stuck at the top, with nothing below? |
| Small | `--size 700x560` | Is anything cut off or on top of something else? |
| Light and dark | `--theme meh_light`, `--theme dracula` | Can you read it all? |
| By day and at night | `TZ=Asia/Tokyo mise look start`, or another place where it's that time | Does the sun fit where the moon did? |
| Empty, full and long | first thread, several, `long` | Does it still line up? |
| With a hundred of each | `--ready --many 100` | Can you find one without scrolling? |
| Running, failed, waiting for you | `slow`, `fail`, any message | Can you tell which is which? |
| Closed and opened again | `reopen` | Are you back where you were? |
| By keyboard | `key:tab`, `key:enter`, `key:esc` | Can you see where you are? |

This is the Linux app. Say that the Windows one wasn't checked: there, the first step also lists WSL systems, and the conversation is a
window of its own over the app, so menus have to be cut out of it. `mise run -- windows` opens it on the user's desktop, so ask first.

## When it doesn't work

`mise trace` lists what happened, and `mise trace SendMessage` shows one from the click to the last program that ran. It still works
after `stop`. Look there before reading code or taking more pictures.

| It says | Do |
| --- | --- |
| `nothing is called …` | Use a name from the list it gives. If it can be clicked and isn't in the list, give it one with `.named()` from `crates/meh-app/src/ui_inspector.rs` |
| nothing, but the picture is of the screen before | `wait:` for something on the new screen before `shot:` |
| nothing, but a field didn't save when you left it | Use `key:enter`. The hidden display never tells the app that a field lost the keyboard |
| `run this first: mise setup` | Ask the user to run `mise setup`. It needs their password |
