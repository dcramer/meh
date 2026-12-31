---
version: alpha
name: meh
description: An app you glance at. Grey and calm until something needs you.
omitted:
  - section: spacing
    reason: There's no scale. ui.rs has the sizes of each part
  - section: components
    reason: They're code, in crates/meh-app/src/ui.rs, ios/Meh/UiPrimitives.swift and android/app/src/main/java/tools/meh/phone/UiPrimitives.kt
colors:
  primary: "#161719"
  on-primary: "#eceae6"
  secondary: "#f0b341"
  on-secondary: "#1b1c1e"
  dark:
    ink: "#191a1d"
    rail: "#0c0d0e"
    raise: "#28292c"
    raise-2: "#36373a"
    pop: "#2f3033"
    line: "#3c3d40"
    text: "#f1efeb"
    quiet: "#acabaa"
    needs-you: "#f0b341"
    news: "#7cc4dc"
    failed: "#ef7b62"
    added: "#7fc08a"
    removed: "#ef7b62"
    focus: "#bbdbe4"
  light:
    ink: "#ffffff"
    rail: "#ebe9e5"
    raise: "#f0eeea"
    raise-2: "#d8d6d2"
    pop: "#e2e0dc"
    line: "#d5d3cf"
    text: "#1b1c1e"
    quiet: "#555658"
    needs-you: "#b87503"
    news: "#167796"
    failed: "#c4412a"
    added: "#1f7a3f"
    removed: "#c13e27"
    focus: "#215e75"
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
    fontSize: 14px
    fontWeight: 400
  note:
    fontFamily: Geist
    fontSize: 12px
    fontWeight: 400
  code:
    fontFamily: Geist Mono
    fontSize: 14px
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

You give agents work and go do something else. So meh is made to be glanced at: grey, quiet and dry, with one thing at most
that catches your eye. All the character is in the drawings, and they stay out of the way of work.

### The same in every app

The desktop app, the mobile apps and the conversation page are one product. **The layout fits the screen. The look doesn't
change.** Colours, type, marks, icons and words are the same everywhere. Where things go, how big you tap, how round corners
are, and the system's own menus and keyboard are up to each app.

**iOS and Android are one mobile product. Change one, change both.** Match design, layout, behavior and features at
the same screen size.

- **Copy what's there, don't design it again.** If a platform's habit disagrees, such as SF Symbols, ours wins.
- **Change one, change them all,** in the same commit. If you can't, file an issue that says what's missing where.
- **Decide it once, in Rust.** What a mark means, which icon stands for what and what a greeting says come from
  [`meh-client`](crates/meh-client).
- **A finger needs 44 points,** from space around the drawing, not bigger type. Subthreads in the sidebar are 36.
- **Compare before calling it done:** the same screen of each app, light and dark.

| | Desktop | iOS and Android |
| --- | --- | --- |
| Colours | [`meh-client`](crates/meh-client/src/theme.rs) | The same, which `mise types` writes |
| Type, marks, buttons | [`ui.rs`](crates/meh-app/src/ui.rs) | [`Typography.swift`](ios/Meh/Typography.swift), [`UiPrimitives.swift`](ios/Meh/UiPrimitives.swift), [`Typography.kt`](android/app/src/main/java/tools/meh/phone/Typography.kt), [`UiPrimitives.kt`](android/app/src/main/java/tools/meh/phone/UiPrimitives.kt) |
| Sizes, corners | [`sizes.rs`](crates/meh-client/src/sizes.rs) and [`corners.rs`](crates/meh-client/src/corners.rs) | The same, with their own values, which `mise types` writes |
| Icons | Lucide, and [`logos`](crates/meh-app/logos) | The same Lucide pack, and meh's drawings in [`Icons`](ios/Meh/Assets.xcassets/Icons). An extension brings its own as `icon.svg` |

## Colors

- **A theme is nine colours,** in [`palettes.rs`](crates/meh-client/src/theme/palettes.rs), and each app has its own choice. The
  rest follows from them, so never write a colour in an app. The ones above are Meh Dark and Meh Light.
- **Night and day** (`primary`, `secondary`) are for the site, the drawings and the icon. There, amber is a ground to draw
  on, not for links or lines.
- **In the app, colour means something happened,** and `needs-you` means that something needs you, or on a pull
  request's icon, that it's in the merge queue. Never decorate with it. Only in the graph does an icon's colour say what
  kind of card it is. The main button is `text` with `ink` on it.
- **A filled mark is for you, and an outline is the agent's.** A dot is `needs-you`, `failed` or `news`. A grey ring is work
  that goes on without you, dashed when that's later; on a sidebar project tile's corner, working shows a small rotating arc
  in the text colour. Working rings take turns while agents work; dots and dashed rings stay still. No mark: nothing to do.
- **The colour goes on the mark, not the words,** and the row doesn't say it again. Beside it is at most one word or time
  that the mark can't say. A pull request is one icon everywhere, in shape and colour as
  [`pull_request.rs`](crates/meh-client/src/pull_request.rs) decides, and never has a dot. A thread that's done has a tick.
- **In the sidebar, marks are on the left,** in one column, so titles always line up.

## Typography

- **Besley** is for the name, a greeting and the site's headings. **Geist** is for people, **Geist Mono** for machines.
- 22 for a page's title, 18 for a heading in a conversation, 15 for what you read and what an agent asks, 14 for
  controls, 12 for what's beside them. On a phone or tablet, 17 for the title on top, 16 for threads and 13 for what's
  beside either.
- **In the sidebar, bold means something's there for you.** What's open has a ground, not weight.

## Layout

- **In a conversation, everything starts on one edge,** and so does what you type. A mark is on that edge with its words 22
  further in. A card starts on it too, and ends where your messages do. Only the message box, and a question or queue on
  it, hangs outside it. On mobile, what you type is 8 further in, clear of the round corner.
- **What shows when you point has room kept for it.** Nothing moves or gets covered.
- **The top row is the title bar.** It sits above the pane, holds the tabs and the window's controls, and is what you drag.
- **A page in settings goes from urgent to rarely read:** what needs you, how it's doing, what you can change, details.
  Versions, commands and addresses are in the details, never in a list. There are two exceptions: an update's row names the
  version, since that's what's new, and a connector's its host, since a name alone could pass for another.
- **What doesn't fit ends in "…",** with all of it in the tooltip. A mark always stays, and a host loses its start, since half
  a name could pass for another.
- **Up to eight things are a plain list.** More get a search, and a menu then shows five. `is_many` in
  [`filter_threshold.rs`](crates/meh-client/src/filter_threshold.rs) decides.

## Elevation & Depth

- **No shadows, and no borders to set a box apart.** Give it a ground that differs enough to see. The sidebar is darkest, then
  the page, then cards and the composer, then popups, then what you said.
- **A field is `raise-2` and never gets an outline.** `ui::input` draws them all.
- **What you point at is fainter than what's chosen.** Choosing something never moves what's next to it.
- **A toast is `text` with `ink` on it:** what happened on top, why below.

## Shapes

The bigger the thing, the rounder: a button 6, a card 8, a popup 10, a page in a conversation 12. The mobile apps are rounder:
10, 14, 20, and 26 for a page beside another. What's at the bottom is a circle or a pill.

**What you said is one bubble,** sent or not. `Bubble` in [`corners.rs`](crates/meh-client/src/corners.rs) has its corner and the
room around its words together, since a rounder corner needs more room.

A small action everyone knows is an icon, with its name in a tooltip: open, copy, save, zoom, close. Anything else says what it
does in words.

## Motion

Only news moves, and you never have to wait for it. [docs/motion.md](docs/motion.md) says which piece to use.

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
- **Say it once.** A spinner beside “Updating” is the whole story. A name, an icon or a lit button has said it too. Add a second
  line only for what they'd ask next. If there's nothing, leave it out, don't reword it.
- **Two short sentences beat a clever one.** Don't leave out so many words that it turns into a riddle.

| We'd say | Not |
| --- | --- |
| Good evening. | Ship faster while you sleep! |
| A meta-harness, named accordingly. It turns your computers into one private cloud for coding agents. | The next-generation agent platform |
| Nothing needs you. Meh. | You're all caught up! 🎉 |
| Updating | Updating. This app is sending it. |
| Live | Live. What the agent sees |
| No changes yet | No changes yet. Files the agent edits show up here. |
| 0.4.4 crashed, so meh rolled it back. | 0.4.4 crashed, so it went back. |
| Its sign-in expired | Its sign-in ran out |
| atlas is offline, and this conversation lives there. | atlas is offline, and its threads' conversations stay there. |

**One joke at a time, where nobody's in a hurry:** an empty screen, a tip, a release, a drawing. In the docs, at most in a
description or a first line. What they see fifty times a day stays plain, greetings included.

**No jokes when something's wrong or at stake:** errors, questions from an agent, security, money, or deleting things.
Those are still casual, just plain:

- **Say what happened.** “Paused until 14:30”, not “Rate limit exceeded”.
- **A button says what it does.** “Restart to update”, not “OK”.
- **An error says what to do next.**

**A client** is anything that connects to a gateway to follow threads: the desktop app, the
iOS or Android app or a script. **The app** is only the desktop program. An MCP app is a page in a conversation.

The name is always lowercase, except when it's a word: “Nothing needs you. Meh.” Everything else is in sentence case.

## Drawings

Everything is engraved: one ink on one ground, with light and shade made of lines. Code draws it, from one face, in
[`face.js`](web/site/src/face.js), and concept pages of the docs carry one in their header from [`plates`](web/site/src/plates).

- **The sun is the gateway, a planet a worker, a moon a thread, a star a client.**
- **Faces are bored.** Lids half down, mouth flat. They can look, sleep or be wide awake, but never smile.
- **One idea in a scene,** shown with an object people know. If it needs arrows, it's a diagram.
- **Light comes from the upper left.** Look at each one by day, by night and on a phone.

## Logo and icons

[`scripts/icons.ts`](scripts/icons.ts) draws them all. Change that, then run `node scripts/icons.ts`. It needs Chrome,
and `npm ci` in `web/site`.

| In [`brand`](brand) | For |
| --- | --- |
| `logo-on-dark.svg`, `logo-on-light.svg` | The face and the name together |
| `wordmark-on-dark.svg`, `wordmark-on-light.svg` | The name alone |
| `face.svg` | One colour or small: a menu bar, a stamp, beside the name in the app |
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

- Don't tilt or outline the logo, and leave some room around it. Only a theme recolours it, inside the app.
- The agents' logos belong to their makers. Show them in one colour, and only to say which agent it is.
