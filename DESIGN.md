---
version: alpha
name: meh
description: An app you glance at. Grey and calm until something needs you.
omitted:
  - section: spacing
    reason: There's no scale. ui.rs has the sizes of each part
  - section: components
    reason: They're code, in crates/meh-app/src/ui.rs and ios/Meh/Kit.swift
colors:
  primary: "#161719"
  on-primary: "#eceae6"
  secondary: "#f0b341"
  on-secondary: "#1b1c1e"
  dark:
    ink: "#191a1d"
    rail: "#0c0d0e"
    raise: "#28292e"
    raise-2: "#35373d"
    pop: "#26272b"
    line: "#3a3d43"
    text: "#f1efeb"
    quiet: "#adaba6"
    needs-you: "#f0b341"
    news: "#7cc4dc"
    failed: "#ef7b62"
    added: "#7fb2ee"
    removed: "#efa06a"
    focus: "#bfd8ea"
  light:
    ink: "#ffffff"
    rail: "#ebe9e5"
    raise: "#f0eeea"
    raise-2: "#e2dfd9"
    pop: "#ffffff"
    line: "#d6d3cc"
    text: "#1b1c1e"
    quiet: "#585651"
    needs-you: "#b87503"
    news: "#1b7a99"
    failed: "#c4412a"
    added: "#1c5fa8"
    removed: "#a04e0c"
    focus: "#1b5e80"
typography:
  name:
    fontFamily: Besley
    fontWeight: 800
    letterSpacing: -0.03em
  title:
    fontFamily: Geist
    fontSize: 22px
    fontWeight: 600
  body:
    fontFamily: Geist
    fontSize: 15px
    fontWeight: 400
    lineHeight: 1.6
  control:
    fontFamily: Geist
    fontSize: 13px
    fontWeight: 400
  note:
    fontFamily: Geist
    fontSize: 12px
    fontWeight: 400
  code:
    fontFamily: Geist Mono
    fontSize: 13px
    fontWeight: 400
    lineHeight: 1.6
rounded:
  control: 6px
  card: 8px
  popup: 10px
  frame: 12px
motion:
  quick:
    duration: 120ms
    timingFunction: cubic-bezier(0.2, 0.8, 0.2, 1)
  usual:
    duration: 200ms
    timingFunction: cubic-bezier(0.2, 0.8, 0.2, 1)
  slow:
    duration: 480ms
    timingFunction: cubic-bezier(0.2, 0.8, 0.2, 1)
---

# How meh looks and sounds

## Overview

You give agents work and go do something else. So meh is made to be glanced at: grey, quiet and dry, with one
thing at most that catches your eye. All the character is in the drawings, and they stay out of the way of work.

[How it looks](https://meh.tools/docs/look/) says the same to people who use it.

### The same in every app

The desktop app, the iPhone app and the conversation page are one product. **The layout fits the screen. The look
doesn't change.** Someone who knows one app should read the other without learning anything.

| The same everywhere | Up to each app |
| --- | --- |
| Colours, and what each one means | Where things go: a drawer, a column, a panel |
| Typefaces, sizes, and which weight says what | How big the area is that you tap or click |
| Marks: their shape, side, order and flash | What you do with it: point, swipe, type on keys |
| Icons, so one thing has one drawing | What it leaves out for lack of room |
| Corners, grounds, and how rows are grouped | The system's own menus, dialogs and keyboard |
| Words: names, states, greetings, errors | Words about the device itself |

- **Copy what's there, don't design it again.** Before you draw something in one app, look for it in the others. If it
  exists, match it. If a platform's habit disagrees, such as SF Symbols or a tinted button, ours wins.
- **Change one, change them all.** A new mark, icon, size or word goes to every app in the same commit. If it can't,
  file an issue that says what's missing where.
- **Decide it once, in Rust.** What a mark means, which icon stands for what and what a greeting says come from
  [`meh-client`](crates/meh-client), and each app only draws them.
- **A finger needs 44 points.** Give it that with space around the drawing, not with bigger type or a bigger icon.
  Threads in the sidebar are the exception, at 36, and 34 for a subthread: they're as wide as the list, and a wrong tap costs nothing.
- **Compare before calling it done.** Put the same screen of both apps side by side, light and dark.

| | Desktop | iPhone |
| --- | --- | --- |
| Colours | [`look.rs`](crates/meh-app/src/look.rs) | [`Look.swift`](ios/Meh/Look.swift) |
| Type and corners | [`ui.rs`](crates/meh-app/src/ui.rs) | [`Type.swift`](ios/Meh/Type.swift) |
| Marks, buttons, rows | [`ui.rs`](crates/meh-app/src/ui.rs), [`rows.rs`](crates/meh-app/src/rows.rs) | [`Kit.swift`](ios/Meh/Kit.swift) |
| Icons | Lucide, and [`logos`](crates/meh-app/logos) | The same files, in [`Icons`](ios/Meh/Assets.xcassets/Icons) |

## Colors

- **Night and day** (`primary`, `secondary`) are for the site, the drawings and the icon. Night is a pale moon on
  near-black. Day is a black sun on amber.
- **On the site, amber is a ground to draw on.** It isn't for links or lines. A link is the text's colour, with a thin
  grey underline.
- **`dark` and `light`** are for the app. There, colour means something happened, and amber only ever means that
  something needs you. Don't use it to decorate, or for a button.
- **Filled is for you, and an outline is the agent's.** A dot is `needs-you` when an agent asked something, `failed`
  when it stopped, and `news` when there's something you haven't read. A grey outline is work that goes on without you,
  and it's dashed when that's later. Nothing means that nobody has to do anything. It's one ring everywhere: in the
  sidebar, on what runs in a conversation and on a plan's steps. Its line is 1.5px and its grey is dimmer than the words', so a dot always wins.
- **A mark flashes while its agent works, and only then.** An agent that asked and works on is a flashing amber dot.
  Once it can't go on without you, the dot is solid. What waits stays still.
- **On a phone, light runs through the words of what's working,** instead of the flashing outline: a thread's title in the
  list, and the last line of the conversation. Under a thumb, a small empty circle looks like something to tick. Dots stay
  as they are. With less motion, the outline is back, and still.
- **In the sidebar, marks are on the right,** in one column. Point at a row and its menu takes the mark's place.
- **Beside a mark is at most one word or time,** and only what the mark can't say: `queued`, `offline`, `paused`, or when it
  really goes on. Why is in the thread. When it would give up waiting isn't when it goes on, so that's left out.
- **The colour goes on the mark, not the words.** The mark says it, so the row doesn't say it again. What needs you is
  first in its project, then what failed, then what's unread, and a screen reader hears which it is. One word is
  coloured: a pull request's status on its card, as on GitHub.
- The main button is `text` with `ink` on it.

The app has a few more greys, in [`look.rs`](crates/meh-app/src/look.rs).

## Typography

- **Besley** is for the name, a greeting and the site's headings.
- **Geist** is for people, **Geist Mono** for machines: code, paths and commands.
- **In the sidebar, bold means something's there for you.** What's open has a ground, not weight. A project's name is
  small and grey, a thread is stronger than its subthreads, and a time is just the time: the mark says what it's for.
- 22 for a page's title, 18 for a heading in a conversation and for what an agent asks you, 15 for what you read, 13 for
  controls, 12 for what's beside them.

## Layout

In a conversation, everything starts on one edge, and so does what you type. A line with a mark, such as a ring, an arrow
or a list's bullet, has the mark on that edge and its words 22 further in, whether or not it's on a card. What belongs to
the line above it, such as a step, starts 22 further in too. Only a card's ground hangs outside the edge, on both sides,
as far as the composer's.

What shows when you point at something has room kept for it, and never covers what's around it. A message's time and
copy icon go under it, on its own edge, or on the line that says which thread it's from.

There's no title bar. The top row of the sidebar and the page is what you drag the window by, and it holds the system's
buttons on a Mac and ours on Windows. [`titlebar.rs`](crates/meh-app/src/titlebar.rs) keeps room for them. On Linux
the desktop still draws its own bar.

A page in settings goes from what's urgent to what you rarely read: what needs you, how it's doing, what you can change,
then the details. Versions, commands and addresses stay in those, never in a list. A connector is the exception: only its
host is under its name, since a name alone could pass for another. The pages are in the order you set
things up: devices, profiles, projects, connectors.

What opens over a conversation, such as a picture, starts and ends where the header above it does. Its bar is on top,
with the name on the left and the close icon last on the right. It never covers the composer.

A name that's too long ends in “…”, and its mark stays. The whole name is in the tooltip.

A connector is two lines, 48 high, in every list: its icon, then its name with its host under it. How it's doing is on the
right, beside the button that deals with it, and never takes the icon's place. While it's fine, that says how it gets in, such
as “Signed in”, and nothing for one that needs neither a sign-in nor a key. One without an icon of its own gets a plug in a
quiet tile, as big and as round as an icon. [`emblem.rs`](crates/meh-app/src/emblem.rs) draws both.

The host gets its room first. Without enough for the rest, the state's words go, then the group gets shorter, then **×** and
the arrow go, and the button becomes its icon. A failure always keeps its mark. A host that's still too long loses its start,
and only up to a dot, since half a name could pass for another. A command loses its end, so it still says that it runs.
[`fit.rs`](crates/meh-app/src/settings/connectors/fit.rs) decides.

An icon comes from the website of the host in its row, in the colours it has there. Where it would vanish, dark on dark or
pale on pale, it's a little smaller on a tile of `text`. The plug is there from the start, and an icon that arrives later
fades in over it, so nothing moves. GitHub has the mark meh already draws. Another site with a listed service's icon keeps
the plug.

A list stays as simple as what's in it. Up to eight things are a plain list. With more, it starts with a search, and a
menu shows at most five: the one that's chosen, then what was used last. What adds another stays in sight below. `is_many`
in [`find.rs`](crates/meh-client/src/find.rs) says when, for every menu, for the pages in settings and for the sidebar.
Models are different: eight at most are in the menu, and all the others are under **More models**, so none is hidden.

## Elevation & Depth

What you said has a lighter ground than what the agent made, so you find it when you scroll.

No shadows, and no borders to set a box apart: give it a ground that differs enough to see. The sidebar is darkest, then the
page, the agent's cards and the composer, and what you said. Only a popup also gets a `line` around it. A toast is `text` with `ink` on
it, like the main button: dark by day, pale by night. What happened is on top, and why is quieter below.

A field is `raise-2` and never gets an outline. By night it's a step lighter while you type in it. By day that step would be darker
and look switched off, so the cursor says it. `ui::input` draws them all, so don't use the component's own. The composer is the one with its own look.

What you point at is always fainter than what's chosen, so two rows never look chosen. `lit` in
[`ui.rs`](crates/meh-app/src/ui.rs) does it. In a menu, the pointer moves the choice instead. Choosing something never
moves what's next to it.

## Shapes

The bigger the thing, the rounder: a button 6, a card or a picture 8, a popup 10, a page in a conversation 12.

A small action everyone knows is an icon, with its name in a tooltip: open, copy, save, zoom, close. Open has the side
panel's icon when that's where it leads, and an arrow out of a box when it leaves meh. Once something's copied, the icon
is a tick for a moment. Anything else says what it does in words.

## Motion

Only news moves, and you never have to wait for it. `quick` answers what you did, `usual` is for what turns up by
itself, `slow` is for what happens once. [docs/motion.md](docs/motion.md) says which piece to use.

## Voice & Content Strategy

meh talks like a colleague who's good at the job and not that impressed by it. Casual, tongue in cheek, and the joke
is on us. It's an app for ignoring your computer, and it's called meh. We know.

- **Casual.** Short words, contractions, “you”. Say it the way you'd say it across a desk.
- **Deadpan.** State it flatly and move on. No winking, no exclamation marks, no emoji.
- **Self-deprecating.** Laugh at meh, never at the person using it, their code or other people's tools. Never sell:
  no “powerful”, “seamless” or “supercharge”.
- **True.** A joke that isn't also a fact gets cut.

**Read it out loud.** If you wouldn't say it to someone at the next desk, rewrite it. What goes wrong is rarely
corporate. It's stiff, or it explains the plumbing:

- **Say what it means for them, not how meh does it.** Nobody asked which program sends what to which. Mention a part of
  meh only if they have to do something about it, such as keep the app open.
- **Use the word everyone uses.** Updating, checking, expired, no matches, rolled back. A fresh way to say an old thing
  reads like a bad translation.
- **Name it before you call it “it”.** A tooltip or a toast has nothing above it to point back to.
- **Say it once.** A spinner beside “Updating” is the whole story. Add a second sentence only for what they'd ask next.
- **Two short sentences beat a clever one.** Don't leave out so many words that it turns into a riddle.

| We'd say | Not |
| --- | --- |
| Go to bed. | Ship faster while you sleep! |
| A meta-harness that runs on your devices and works with any client. We named it accordingly. | The next-generation agent platform |
| Nothing needs you. Meh. | You're all caught up! 🎉 |
| It's late. This can run while you sleep. | Unlock 24/7 productivity |
| Updating | Updating. This app is sending it. |
| Updates after atlas | It goes after the gateway. |
| 0.4.4 crashed, so meh rolled it back. | 0.4.4 crashed, so it went back. |
| Its sign-in expired | Its sign-in ran out |
| No matches. | None by that name. |
| atlas is offline, and this conversation lives there. | atlas is offline, and its threads' conversations stay there. |

**One joke at a time, where nobody's in a hurry:** the splash page, a greeting, an empty screen, a tip, a heading they
could guess anyway (“Hungriest threads”), a release, a drawing. In the docs, at most in a description or a first line.
What they see fifty times a day stays plain, as the joke won't survive it.

**No jokes when something's wrong or at stake:** errors, questions from an agent, security, money, or deleting things.
Those are still casual, just plain:

- **Say what happened.** “Paused until 14:30”, not “Rate limit exceeded”.
- **A button says what it does.** “Restart to update”, not “OK”.
- **An error says what to do next.**

**A client** is anything that connects to a gateway to follow threads: the desktop app, the
iPhone app or a script. **The app** is only the desktop program. An MCP app is a page in a conversation.

The name is always lowercase, except when it's a word: “Nothing needs you. Meh.” Everything else is in sentence case.

## Drawings

Everything is engraved: one ink on one ground, with light and shade made of lines. Code draws it, from one face, in
[`web/site/src/face.js`](web/site/src/face.js). Don't paste in pictures from elsewhere.

| | Stands for |
| --- | --- |
| **Sun** | The gateway |
| **Planet** | A worker |
| **Moon** | A thread, and the agent in it |
| **Star** | A client |

- **Faces are bored.** Lids half down, mouth flat. They can look, sleep or be wide awake, but never smile.
- **Light comes from the upper left.** By day the lines are shade, and by night they're light.
- **One idea in a scene,** shown with an object people know: a sun with an ear trumpet, a moon on a pulley. If it
  needs arrows, it's a diagram.
- **It works in both.** Look at each one by day, by night and on a phone.
- **Each page of the docs has its own.** They're in [`web/site/src/plates`](web/site/src/plates).

## Logo and icons

[`scripts/icons.ts`](scripts/icons.ts) draws them all. Change that, then run `node scripts/icons.ts`. It needs Chrome,
and `npm ci` in `web/site`.

| In [`brand`](brand) | For |
| --- | --- |
| `logo-on-dark.svg`, `logo-on-light.svg` | The face and the name together |
| `wordmark-on-dark.svg`, `wordmark-on-light.svg` | The name alone |
| `face.svg` | One colour or small: a menu bar, a stamp, beside the name in the app's sidebar |
| `moon.svg`, `sun.svg` | Pictures, from about 100 pixels. Smaller, their lines run together |
| `banner.png` | The top of a profile. `android/play-icon.png` is its picture |
| `ios/icon.png` | The app by day, and the App Store: the sun. iOS rounds it |
| `ios/icon-dark.png`, `ios/icon-tinted.png` | The app on a dark or tinted home screen: the moon, with the sun's face, size and place. The dark one is also the front layer in Icon Composer |
| `android/foreground.png` | In front of `primary`, at 108 dp. Android cuts the shape |
| `android/monochrome.svg` | Themed icons |
| `android/notification.svg` | Notifications, which only use its shape |
| `android/play-icon.png`, `android/play-feature.png` | Google Play |

The site's are in [`web/site/public`](web/site/public), the desktop app's in
[`crates/meh-app/icons`](crates/meh-app/icons), and the iPhone app's in
[`ios/Meh/Assets.xcassets`](ios/Meh/Assets.xcassets).

- Don't recolour, tilt or outline the logo, and leave some room around it.
- The agents' logos belong to their makers. Show them in one colour, and only to say which agent it is.
