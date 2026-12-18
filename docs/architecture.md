# Who decides what

meh has a gateway, workers and clients. Each decision has one owner, and clients own very few. How each part works is
in [the docs](../web/site/src/content/docs/docs/index.mdx). This is about where new code goes.

## The owners

| | Decides | Such as |
| --- | --- | --- |
| **Gateway** | What's shared, or takes more than one device to know | Who's let in, settings, which worker gets a thread, sign-ins, what other services say, which device rings |
| **Worker** | Everything about its own threads | What a message does, when a turn starts and ends, folders, when a thread is archived |
| **Client** | What this person sees on this screen, and what belongs to this device | Layout, order, words, drafts, notifications it was sent, its microphone, its window |

So the logic isn't all on the gateway. It passes on what happens in a thread, and doesn't decide it. That's why threads
carry on when the gateway is off.

## Clients

Each is made for one job, and leaves out what that job doesn't need.

| | For | Only it has |
| --- | --- | --- |
| **Desktop app** | Everything, setup included | Adding devices, installing `mehd`, the panel, speech |
| **iPhone app** | Reading, answering and starting threads | The camera for pairing |
| **`meh`** | Scripts and terminals | Names to type, JSON, exit codes |
| **Conversation page** | Showing one thread, inside the two apps | How events become turns on the screen |

Both apps are built on [`meh-client`](../crates/meh-client): the connection, copies, and what they show.
[`meh-desktop`](../crates/meh-desktop) has what only the desktop app can do, and the iPhone app doesn't compile it.
`meh-desktop` uses `meh-client`, never the other way.

Slim is about decisions, not lines. Drawing a window takes a lot of code, and that's fine.

## Where a rule goes

Ask in this order:

1. **Would it still have to happen with every client closed?** It goes in the gateway or a worker.
2. **Would it be wrong if two clients answered differently?** The gateway or a worker decides, and says the answer in its
   own field. Clients show it.
3. **Does a client need the answer before it can ask,** to show a choice or say why not? The rule goes in `meh-proto` or
   `meh-link`, and both sides call it. The gateway still decides. `place::pick` works like this.
4. **Is it only how something looks or reads?** It goes in `meh-client` if both apps show it or could, and in the app if
   not. What only a desktop app can do, such as setting up a device, goes in `meh-desktop`.

Then:

- **A client sends what someone wants,** not the steps to get there. If it takes several requests that only make sense
  together, it should be one, or closing the app halfway leaves half of it.
- **A client never reads meaning out of a sentence.** Words are for people. If a client has to act on it, it's a field.
  What a command says went wrong is a `Problem` with a `Reason`, which `--json` prints. A shell script uses its exit code.
  What the gateway's API says went wrong has an `ErrorCode`. Only `ErrorCode::guessed` reads a status, for an older
  gateway that sends no code.
- **What you change shows before it's confirmed.** The app sends it and shows what will come of it meanwhile. News from the
  gateway takes the guess's place, and the app never keeps one. If it's refused, the app puts things back and says so.
  `meh-client/src/changes.rs` does this. When nobody can know what comes of it, such as an update or a sign-in, the app
  shows that it's under way instead. `docs/motion.md` has the rest.

## When something may be wrong with a device

There's one way to say it and one way to act on it, whatever noticed it.

| | Where | Does |
| --- | --- | --- |
| **`Concern`** | `meh-link/src/concern.rs` | Names what there is to ask about a device |
| **`Gateway::raise`** | `gateway/concerns.rs` | Keeps it in the shared settings until it's answered, and logs it. Only the gateway raises one |
| **`Suspended`** | `gateway/suspending.rs` | Cuts a device off until it's resumed, and settles its questions. It doesn't know who asked, or care why |
| **Words and answers** | `meh-client/src/concerns.rs` | The line, the detail, the notification, and what to choose from |

What notices something reports a fact, as `gateway/receipts.rs` does, and neither asks nor suspends by itself. A new
concern is a name in `Concern`, a call to `raise`, and its words. It won't compile without the words. The apps draw
whatever is there, and an older app says that something needs a look.

A device can't answer a question about itself, or resume another while it has one. `Outdated` is no question: it's
over once the device is updated, and until then `Device::takes_threads` is false. What should happen in each
situation, also with only one client, is in [scenarios.md](scenarios.md).

This is for devices. A connector or profile that needs you says so in its own state.

## What clients do on purpose

These look like the gateway's job, and aren't:

- **Setting up a device,** through SSH, WSL or a command. There may be no gateway yet.
- **Moving between two gateways.** They don't know each other, and the app is let in to both. It introduces them, and they
  do the rest.
- **Opening the browser to sign in,** and catching the way back. The gateway or the worker keeps the sign-in, never the app.
- **Updating itself,** and bringing the `mehd` that came with it.
- **Running extensions.** They add to the app, so they run in it. [extensions.md](extensions.md#where-it-runs) says why.
- **Speech to text,** so what you say stays on the device.
- **Keeping a message that couldn't be sent.** The gateway never got it, so only the app can send it once it's back, or
  say why it didn't. The desktop app's outbox is in `meh-client/src/outbox.rs`, and the iPhone app has its own.

## Where it isn't so yet

- [What a thread is doing](https://github.com/dcramer/meh/issues/146) has more than one answer, so `meh` and the app can differ.

The commit that fixes one takes it off this list.
