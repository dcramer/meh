# Motion and small words

`mise x -- cargo run -p meh-app -- --gallery` shows every piece and line. `--slow` makes the whole app six times slower. For the
page, `npm run dev` in `web/conversation` has an "arriving" scene.

## Which piece

The app's are in `meh-app/src/motion.rs`, and the page's in `web/conversation/src/motion.ts` and `style.css`.

| When | In the app | On the page |
| --- | --- | --- |
| Something turns up by itself | `arrive`, `arrive_in_turn` | `arrive` |
| You opened it: a menu, a dialog | `ui::float` | `open` |
| It goes away | `leave` | |
| A value changes: a switch, a meter | `follow` | a CSS transition |
| A list's order changes | `RowTransitions` | `slide` |
| An agent is working | turn-taking ring through `ui::mark`, or corner spinner on sidebar project tiles | in the styles |
| You wait for meh itself | `ui::spinner`, or `update_ring` for a device | `ring` |
| Something finished, or needs you | `pop`, `ripple` | |

`QUICK` answers something you did, `USUAL` is for what turns up by itself, and `SLOW` for what happens once.

## Rules

- **Only news moves.** Coming back to a screen isn't news. `News::of` remembers what you've seen, by a lasting key. The moon
  or sun on a new thread is the one exception. Don't add a second.
- **Working rings take turns, and dots never flash.** Only waiting for meh — and a working thread's sidebar corner badge — turns.
- **What never ends stays cheap:** 30 frames a second at most, and nothing laid out again.
- **Nothing pushes and nothing waits.** Fade and shift a few pixels, never move a neighbour, and take clicks meanwhile.
- **Less motion means none.** The pieces see to it. What moves without them checks for itself.
- **An ID made from what's shown starts over at each change.** Give a row a key that lasts. A menu gets a new one each time
  it opens.
- **A popup over the conversation** needs an opening cut in the web view. That's there from the start and stays put.

## What you change shows right away

`ClientState::tell` and `ClientState::change` show what will come of it at once, and put it back with a word of why if it's refused.
The build checks it: a new command doesn't compile until `pending_changes.rs` says what it shows. When nobody can know what comes
of it, such as a sign-in, `ui::working` shows on the button that it's under way.

## When to say something

A toast covers what someone is reading, so it's for what they can't see. The first row that fits:

| What happened | Say it |
| --- | --- |
| The screen shows it | Nowhere |
| It's under way, or a button copied something | On the button or the row |
| What someone typed won't do | Under the field, with the dialog still open |
| It didn't work, and nothing says so | `failed`: what didn't happen, then why. `failed_for_now` has **Try again** |
| It worked, and nothing says so | `done_unseen` |
| It has to wait for your answer, even until tomorrow | A `What` in `meh-link/src/api/todos.rs`: one row in the bell, for as long as it's true |
| It can't be done now | `cant`: why, and what to do |

## Greetings and tips

**A line** goes in `meh-client/src/empty_states.rs`. It's true, dry and brief, never cheers, and never replaces something
you need to know. Errors and questions don't get one.

**A tip** goes in `meh-app/src/tips.rs`, between two about something else. It's for what meh does that an agent alone
doesn't, such as threads on other devices. Not what any agent can do, what's for scripts, or what a button says already.
Keys come from `keys.rs`.
