# Motion and small words

How meh moves, when it says something, and what it says when it doesn't strictly have to. The pieces are ready;
this is when to use which.

| | |
| --- | --- |
| `crates/meh-app/src/motion.rs` | The app's pieces |
| `crates/meh-app/src/peek.rs` | The moon or sun on a new thread |
| `crates/meh-app/src/places.rs` | Rows that change places in a list |
| `crates/meh-app/src/update_ring.rs` | How far a device's update is |
| `crates/meh-app/src/toasts.rs` | What it says over the screen |
| `web/conversation/src/motion.ts`, `style.css` | The conversation page's |
| `crates/meh-client/src/pleasantries.rs` | Every greeting and quiet-moment line |
| `crates/meh-app/src/tips.rs` | The tips under a new thread's message box |

## See them

```
cargo run -p meh-app -- --gallery
```

It shows every piece and every line, and needs no gateway. You can play them again, slow
them down, switch to less motion, and change between light and dark. `--slow` does the same
to the whole app: everything takes six times as long. Release builds have neither.

For the conversation page, run `npm run dev` in `web/conversation` and choose the
"arriving" scene.

## Which piece

| When | In the app | On the page |
| --- | --- | --- |
| Something turns up by itself | `arrive` | `arrive` |
| Several turn up together | `arrive_in_turn` | `arrive(node, turn)` |
| You opened it: a menu, a dialog | `ui::float` | `open` |
| It goes away | `leave` | |
| A connector's icon takes the plug's place | `emblem` | |
| A value changes: a switch, a meter | `follow` | a CSS transition |
| A list's order changes | `Places` | `slide` |
| A thread needs you | `ui::live_mark` | in the styles already |
| An agent is working | `flash`, which `ui::mark` does when you say it works. On a phone, `WorkingWords` | in the styles already |
| You wait for meh itself | `ui::spinner` | `ring`, which fills as it gets there, or turns when nobody can say how far it is |
| A device updates | `update_ring`, which fills as far as anyone knows, turns when nobody does, and ends with a tick | |
| Something finished | `pop` | |
| Something needs you | `ripple` | in the styles already |

There are three lengths. `QUICK` answers something you did, `USUAL` is for what turns up by
itself, and `SLOW` is for what happens once and is worth seeing. The app and the page each
have a copy of the numbers, and a test fails if they differ.

## What you change shows right away

Archive a thread, flip a switch, give something a new name: you know what comes of it, so the app shows
that at once and tells the gateway meanwhile. In both apps that's `Board::tell` and `Board::change`
(`crates/meh-client/src/board.rs`), which lay the change over what the gateway says (`changes.rs`). If it fails, they
put things back and say so.

The build checks this. `Board::index` can only be read, a new command doesn't compile until `changes.rs` says what
it shows, and Clippy refuses to send one past the board. An exception needs an `#[expect]` that says what shows
it instead.

When you can't know what comes of it, such as an update or a sign-in, show that it's under way on what was
clicked: `ui::working` in the button, or in its row. It stays there until there's an answer.

## When to say something

A toast covers what someone is reading, so it's for what they can't see. Find the first row that fits:

| What happened | Say it |
| --- | --- |
| The screen shows it: a row went, a switch moved, a page opened | Nowhere |
| It's under way | On the button or the row |
| A button copied something | On the button: `copy_button`, then `copy` |
| What someone typed won't do | Under the field, with the dialog still open |
| It didn't work, and nothing on screen says so | `failed`: what didn't happen, then why. `failed_for_now` also has **Try again** |
| It worked, and nothing on screen says so: a file was saved, a move you walked away from is done | `done_unseen` |
| It has to wait for your answer, even until tomorrow: a device joined, a key was copied, nobody is signed in there | A line at the bottom of the sidebar. About a device, it's an `Ask`, as in `gateway-access.md`, and `render_asks` draws it, for as long as it's true |
| It can't be done now, such as sending to a device that's offline | `cant`: why, and what to do |

A toast stays for as long as it takes to read. A failure stays twice as long, and can be closed. Time only
counts while the window is in front and the pointer is somewhere else. There are never more than three.

## Rules

- **Only news moves.** Coming back to a screen isn't news, so nothing moves the first time
  you see it. In the app, `News::of` remembers what you've seen: give it a lasting key and
  what it shows now, and it answers only when that changed.
- **The moon and the sun are the exception.** On a new thread, one of them looks over the edge of the
  message box. It follows the pointer, reads along and falls asleep, and none of that is news. It's
  the only thing that moves for company, on the one screen where nothing is going on yet, and it
  has nothing to say. Don't add a second.
- **Work going on flashes, and nothing else does.** The mark fades to about a third and comes back, once every 2.4
  seconds, and all of them in the app together. It says that the agent is working: a grey outline when it doesn't need
  you, and an amber dot when it asked you something and works on. Nothing in it turns, grows or jumps. The sidebar and
  the conversation show the same mark, as it's the same work. What goes on later stays still, and so does
  a command the agent left running. On a phone, light runs
  through the words instead of a grey outline, also every 2.4 seconds, and stops while the sidebar is out of sight.
- **What never ends stays cheap, and has no steps you can see.** Work can last for hours, so the app draws the mark
  30 times a second at most, and nothing is laid out again for it. That's smooth only because each step is a few
  shades: something that moves or changes faster needs more, so slow it down instead.
- **Only waiting for meh turns.** `ui::spinner` and `update_ring` are for what you're watching and what's soon over,
  such as setting up a device or its restart. An agent's work is neither.
- **A tip takes its turn.** Under the same box, another one arrives every 15 seconds. It stays put while
  you type, and with less motion until you come back.
- **IDs last.** An ID made from what's shown is a new thing at each change, and starts over
  instead of moving on. A menu is the opposite: it gets a new ID each time it opens.
- **The one that moved goes on top.** When a list's order changes, every row slides from
  where it was. The one you moved passes over the others and hides them, so two titles never
  show through each other. A dragged row starts from where you let it go. `Places` does all
  of it: give each row a key that lasts wherever in the list it goes, and call `next` once
  a frame.
- **Nothing pushes.** Fade and shift by a few pixels, and never animate what moves its
  neighbours.
- **Nothing waits.** Everything can be clicked while it's still arriving.
- **Colour still means state.** Motion doesn't bring its own.
- **The web view is cut once.** A popup over the conversation needs an opening in it. The
  opening is there from the start and stays put while the popup rises inside it.
- **Less motion means none.** The pieces see to it, and so does the page's stylesheet.
  Anything that moves without them has to check for itself. It follows the system.

## Adding a line

Put it in `pleasantries.rs`: a new `Moment`, or another line for one that's there. The
first is the plain one. `say(moment, now)` picks by the day, so it doesn't change while you
look at it.

The voice is dry and brief. A line is true, never cheers and never asks for attention. It
never replaces something you need to know, so errors and questions don't get one. A test
checks the form: whole sentences, at most 60 characters, no exclamation marks.

## Adding a tip

Put it in `tips.rs`, between two about something else. They go round in that order, starting anywhere.

A tip is for what meh does that an agent alone doesn't: threads on other devices, tags, agents that hand
each other work. Leave out what any agent can do, what's for scripts, and what a button on the screen says
already. Check in the code that it's true, and change it along with what it's about. Tags and code go in
backticks, and keys come from `keys.rs`, as they differ on a Mac. A test checks the form: whole sentences, at most 100 characters, no exclamation
marks.
