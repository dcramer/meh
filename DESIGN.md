---
version: alpha
name: meh
description: An app you glance at. Grey and calm until something needs you.
omitted:
  - section: spacing
    reason: There's no scale. Each part has its own, in the code
  - section: rounded
    reason: Corners have names, in crates/meh-client/src/corners.rs
colors:
  primary: "#161719"
  on-primary: "#eceae6"
  secondary: "#f0b341"
  on-secondary: "#1b1c1e"
  dark:
    ink: "#141517"
    rail: "#0c0d0e"
    raise: "#232426"
    raise-2: "#2a2b2d"
    pop: "#1e1f21"
    main: "#c4c3c0"
    line: "#37383b"
    text: "#f1efeb"
    quiet: "#aaa9a7"
    needs-you: "#f0b341"
    news: "#7cc4dc"
    failed: "#ef7b62"
    added: "#7fc08a"
    removed: "#ef7b62"
    focus: "#bbdbe4"
  light:
    ink: "#f6f4f0"
    rail: "#ebe9e5"
    raise: "#e6e4e0"
    raise-2: "#dcdad6"
    pop: "#fefdfd"
    main: "#3a3b3c"
    line: "#cccac6"
    text: "#1b1c1e"
    quiet: "#535454"
    needs-you: "#b87503"
    news: "#097190"
    failed: "#bd3a23"
    added: "#167439"
    removed: "#ba3720"
    focus: "#1b5a70"
typography:
  name:
    fontFamily: Besley
    fontWeight: 800
    letterSpacing: -0.03em
  title:
    fontFamily: Geist
    fontWeight: 600
  body:
    fontFamily: Geist
    fontWeight: 400
    lineHeight: 1.6
  control:
    fontFamily: Geist
    fontWeight: 400
  note:
    fontFamily: Geist
    fontWeight: 400
  code:
    fontFamily: Geist Mono
    fontWeight: 400
    lineHeight: 1.6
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
| Type and parts | [`ui`](crates/meh-app/src/ui) | [`Typography.swift`](ios/Meh/Typography.swift), [`UiPrimitives.swift`](ios/Meh/UiPrimitives.swift), [`Typography.kt`](android/app/src/main/java/tools/meh/phone/Typography.kt), [`UiPrimitives.kt`](android/app/src/main/java/tools/meh/phone/UiPrimitives.kt) |
| Sizes, corners | [`sizes.rs`](crates/meh-client/src/sizes.rs) and [`corners.rs`](crates/meh-client/src/corners.rs) | The same, with their own values, which `mise types` writes |
| Icons | Our own in [`brand/icons`](brand/icons), which the skill `draw-icon` adds to, and other companies' [`logos`](crates/meh-app/logos) | The same, and the logos in [`Icons`](ios/Meh/Assets.xcassets/Icons). An extension brings its own as `icon.svg` |

## Colors

- **A theme is nine colours,** in [`palettes.rs`](crates/meh-client/src/theme/palettes.rs), and each app has its own choice. The
  rest follows from them, so never write a colour in an app. The ones above are Meh Dark and Meh Light.
- **Night and day** (`primary`, `secondary`) are for the site, the drawings and the icon. There, amber is a ground to draw
  on, not for links or lines.
- **In the app, colour means something happened,** and `needs-you` means that something needs you, or on a pull
  request's icon, that it's in the merge queue. Never decorate with it. Only in the graph does an icon's colour say what
  kind of card it is. The main button is `main` with `ink` on it, a little softer than the words.
- **A filled mark is for you, and an outline is the agent's.** A dot is `needs-you`, `failed` or `news`. A grey ring is work
  that goes on without you, dashed when that's later; on a sidebar project tile's corner, working shows a small rotating arc
  in the text colour. Working rings take turns while agents work; dots and dashed rings stay still. No mark: nothing to do.
- **The colour goes on the mark, not the words,** and the row doesn't say it again. Beside it is at most one word or time
  that the mark can't say. A pull request is one icon everywhere, in shape and colour as
  [`pull_request.rs`](crates/meh-client/src/pull_request.rs) decides, and never has a dot. A thread that's done has a tick.
- **In the sidebar, marks are on the left,** in one column, so titles always line up.

## Typography

- **Besley** is for the name, a greeting and the site's headings. **Geist** is for people, **Geist Mono** for machines.
- **Pick a size by what the words are,** from [`sizes.rs`](crates/meh-client/src/sizes.rs). `title` is for the title of a page.
  `body` is for what you read, and what an agent asks. `control` is for what you click, type in or choose from. `label` is for
  tabs and other small names. `note` is for a time, a count or a line under a name. `fine` is only for numbers in a chart and
  code in a narrow space. Phones add `bar_title`, `thread_title` and `greeting`.
- **In the sidebar, bold means something's there for you.** What's open has a ground, not weight.

## Layout

- **In a conversation, everything starts and ends on the same two edges:** text, cards, your messages, a question and the
  message box. Nothing hangs outside them. A mark is on the edge with its words 22 further in.
- **What shows when you point has room kept for it.** Nothing moves or gets covered.
- **Both panes are the same thing.** They have one background, flat to the window's edges, with a `line` between them, and the
  same tabs, margins and buttons. Only what's in them differs. Just the sidebar has a ground of its own.
- **The top row is the title bar.** Each pane's tabs are above it: the threads at the left, and what the open thread has open at
  the right. It also holds the window's controls, and is what you drag. What doesn't fit there goes behind "2 more", and a narrow
  window shows one row.
- **A page in settings goes from urgent to rarely read:** what needs you, how it's doing, what you can change, details.
  Versions, commands and addresses are in the details, never in a list. There are two exceptions: an update's row names the
  version, since that's what's new, and a connector's its host, since a name alone could pass for another.
- **What doesn't fit ends in "…",** with all of it in the tooltip. A mark always stays, and a host loses its start, since half
  a name could pass for another.
- **Up to eight things are a plain list.** More get a search, and a menu then shows five. `is_many` in
  [`filter_threshold.rs`](crates/meh-client/src/filter_threshold.rs) decides.

## Elevation & Depth

- **A line holds things, and a fill is what you press or have chosen.** The message box, menus, cards and groups of rows have a
  1 px `line` around them, from `outlined` on each platform. Buttons, the open tab, the chosen row and what you said are filled
  and have none. A line never sits inside another, except between rows and around what you type in. No shadows.
- **What floats is lighter than the page.** `pop` is for menus, the inbox, dialogs and the message box. On phones, it's also for what
  floats over a screen, such as the search field and the round buttons, and it has the line too.
- **A field looks like the message box,** `pop` with a line, so you can tell it from a button. Each app has one part for it.
- **What you point at is fainter than what's chosen.** Choosing something never moves what's next to it.
- **A toast is `text` with `ink` on it:** what happened on top, why below.

## Shapes

Corners have names, in [`corners.rs`](crates/meh-client/src/corners.rs), from least to most round. `small` is for a tick box or a
tiny picture, `control` for what you click or type in, `card` for a box in a pane or a conversation, `popup` for a dialog, a toast
and a group of rows, and `frame` for a menu. Phones are rounder under the same names, and the buttons
at the bottom of their screen are circles or pills.

**What you said is one bubble,** sent or not. `Bubble` in [`corners.rs`](crates/meh-client/src/corners.rs) has its corner and the
room around its words together, since a rounder corner needs more room.

## Components

A screen puts shared parts together. It never sets a text size, a corner or a hover of its own. If a part almost fits, give it a
variant, so the next screen has it too. A new part is only for a kind of thing there isn't yet. Lint refuses what's drawn by
hand, and says which part to use.

### Buttons

**One main button in a view,** for what most people came to do. The others are plain, on `button_tint` at the strength that
`BUTTON` in [`theme.rs`](crates/meh-client/src/theme.rs) gives it, so they stand out as much on any ground and in any theme. One
that's off is plain too, with faint words. If they matter less, or
many stand in a row, they're quiet, and only get a ground when you point at them. In the dialog that asks if you want to delete
something for good, the button is filled red. In the menu that opens that dialog, only the words are red.

**Regular is the usual size.** Compact is for a bar or a card that's already full of other things. On a phone everything you tap
has room for a finger, so there's no compact there. Its main button is round, at the bottom, where a thumb reaches it.

**An icon alone is for an action everyone knows:** open, copy, save, zoom, close. On the desktop its name is in a tooltip. A phone
has none, so if you'd need the tooltip, use words.

### Choosing

**A switch turns something on at once.** A tick box waits for a button, or picks several things from a list.

**Two to four short choices are segments,** all in view. More, or longer ones, are a menu that shows what's chosen. There are two
exceptions. In a dialog that asks how to go on, the choices are lines with a circle, one below the other. If each choice has a
number or a picture to show, it's a tile.

**In a dialog with steps, more than a few choices that each open the next step are tiles,** two to a row, with a logo, a name and one
short line. On a phone they're rows in a sheet, since two columns would cut the names off. Every step is the same size,
and what it usually shows fits. If more does come, a scroll bar and a fade say so, never words.

### Rows and tabs

**A list of things is rows,** and the whole row opens it. Everything else you can do with a thing is behind "More" at its end. One
action people need often can stand beside that, and shows when you point at the row. On a phone, all of it is behind a long
press.

**A chosen row keeps its ground.** In a list you steer with the arrow keys, there's also a lit row, which only says where you are.
A tab is for something that stays open beside others, not for a choice.

### Over the page

**A dialog is only for what can't go on without an answer.** A menu opens where you clicked. A toast says what happened. On a
phone, a dialog and a longer menu come up from the bottom as a sheet.

## Motion

Only news moves, and you never have to wait for it. [docs/motion.md](docs/motion.md) says which piece to use.

## Voice & Content Strategy

**Write what any well-made app would say.** Most text in meh is a label, a status or an error, and nobody should notice how it's
worded. The personality below is only for the places listed under “One joke at a time”.

- **Use the standard term, even if it's longer or technical:** snooze, decline, resume, attachment, API key, unexpected response.
  Don't describe something that has a name.
- **Name the subject.** “This project”, “Your answer”, “GitHub”. Write “it”, “that” or “the one” only if the same sentence, or the
  title right above, names what it stands for. In a list or far down a page, name it again. “This device” is only the one
  they're holding.
- **Software doesn't talk, want, wait its turn, come along or go.** It returns, rejects, requires, queues, moves and deletes.
- **State the fact, not a scene or a lesson.** What will the phone be able to do? Don't tell what somebody might do with it.
- **Keep a warning to a few words.** Explain or advise only if the person has to act. Never put a caveat under a list they choose from.
- **Say it once.** A spinner beside “Updating” is enough, and so is a name, an icon or a lit button. Add a second line only for
  what they'd ask next.
- **Leave out how meh works inside,** unless they have to do something about it, such as keep the app open.
- **Use one term for one thing.** US spelling: canceled, anymore. An image, not a picture. Characters, not letters. A key or
  sign-in is rejected, a server responds, a setting is turned on or off. Write a path as Settings > Devices.
- **Write full, ordinary sentences** where a label won't do. Use contractions and “you”. Don't clip a sentence until it's a riddle.

To check a line, imagine it in GitHub, Linear or macOS. If it would stand out there, rewrite it.

| Write | Not |
| --- | --- |
| This phone will be able to run commands on your devices. | Whoever opens meh on this phone can then run things on your devices. |
| Couldn't snooze notification | Couldn't put that off |
| Tool output and images | What steps returned, and pictures |
| Couldn't update: the connector is offline | Its new version couldn't come, since the connector is offline |
| GitHub returned an unexpected response | GitHub said something odd |
| This message was already sent. | Too late, the agent already took this one. |
| This removes the project from all devices. | It's gone from meh on every device. |
| Updating | Updating. This app is sending it. |
| No changes yet | No changes yet. Files the agent edits show up here. |
| 0.4.4 crashed, so meh rolled it back. | 0.4.4 crashed, so it went back. |

**The personality** is a colleague who's good at the job and not that impressed by it. It's an app for ignoring your computer, and
it's called meh. We know.

- **Deadpan.** State it flatly and move on. No winking, no exclamation marks, no emoji.
- **Self-deprecating.** Laugh at meh, never at the person using it, their code or other people's tools. Never sell:
  no “powerful”, “seamless” or “supercharge”.
- **True.** A joke that isn't also a fact gets cut. “Nothing needs you. Meh.”, not “You're all caught up! 🎉”.

**One joke at a time, where nobody's in a hurry:** an empty screen, a tip, a release, a drawing. In the docs, at most in a
description or a first line. What they see fifty times a day stays plain, greetings included.

**No jokes when something's wrong or at stake:** errors, questions from an agent, security, money, or deleting things.

- **Say what happened.** “Usage limit reached. Resets at 14:30.”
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
