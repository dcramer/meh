# Who decides what

meh has a gateway, workers and clients. The gateway has what's shared and carries everything between the others. Each
decision has one owner, and clients own very few. How each part works is
in [the docs](../web/site/src/content/docs/docs/index.mdx). This is about where new code goes.

## The owners

| | Decides | Such as |
| --- | --- | --- |
| **Gateway** | What's shared, or takes more than one device to know | Who's let in, settings, which worker gets a thread, sign-ins, what other services say, what's known of each device, which skills a message can name, statistics, notifications, which device rings |
| **Worker** | Everything about its own threads | What a message does, when a turn starts and ends, folders, when a thread is archived |
| **Client** | What this person sees on this screen, and what belongs to this device | Layout, order, words, drafts, showing the notifications it was sent, its microphone, its window |

So the logic isn't all on the gateway. It passes on what happens in a thread, and doesn't decide it. That's why threads
carry on when the gateway is off.

Who the gateway lets in, and what it does about a device it isn't sure of, is in [gateway-access.md](gateway-access.md).

## Clients

There are two kinds, and which one it is settles what it may have:

| | Is | May |
| --- | --- | --- |
| **Full client** | The desktop app | Manage everything: devices, accounts, connectors, settings, the gateway itself |
| **Thin client** | The iPhone app | Read, answer and start threads, and start a new project. It has no controls that manage anything, and says that those are on your computer |

The gateway holds each to it, in [`shared/access.rs`](gateway-access.md#what-a-device-may-do). A thin client doesn't show what it
would be refused. What it needs to show comes from the gateway, since it can't ask a device.

Each client is made for one job, and leaves out what that job doesn't need.

| | For | Only it has |
| --- | --- | --- |
| **Desktop app** | Everything, setup included | Adding devices, installing `mehd`, the panel |
| **iPhone app** | Reading, answering and starting threads | The camera for pairing |
| **`meh`** | Setting a device up, and finding out what's wrong when the apps don't work | A terminal, JSON, exit codes |
| **Conversation page** | Showing one thread, inside the two apps | How events become turns on the screen |

Both apps are built on [`meh-client`](../crates/meh-client): the connection, copies, and what they show.
[`meh-desktop`](../crates/meh-desktop) has what only the desktop app can do, and the iPhone app doesn't compile it.
`meh-desktop` uses `meh-client`, never the other way.

Two things in `meh-client` own what an app does with threads, and each app has one of each:

- **`Board`** in `board.rs` has the list of threads, what changed but isn't confirmed, and what waits to be sent.
- **`Conversation`** in `conversation.rs` has the open thread: its events, what the page is told, and what the page asks
  for. An app gives it a `View` that runs JavaScript, and gets back a `Wants` for what only the app can do, such as
  opening a link, filling the clipboard or showing its own screens. The desktop's panel has one more for a large block.
  [What an app has to do](../web/conversation/README.md#what-an-app-has-to-do) to show one is short, and the same for any.

An app doesn't keep any of this itself. Where the iPhone differs on purpose is in [ios.md](ios.md#where-it-differs-from-the-desktop).

Slim is about decisions, not lines. Drawing a window takes a lot of code, and that's fine.

## Clients and devices

A client talks to the gateway and nothing else. The gateway passes some of what it's asked on to a device, because only
that device can do it, right then:

| Passed on | Such as |
| --- | --- |
| **What someone does to a thread** | Send, stop, answer, archive |
| **What someone looks at, while they look** | A file, a panel, a live screen, a terminal, a connector's calls |
| **Setting up that device or its accounts** | Finding its repositories, signing in, adding a key |

Anything else a device knows, it reports. The gateway keeps it, and clients hear it as `News` or ask the gateway. Then
it's there while the device is off, it's the same in every client, and a thin client has it too.
[What was used](#what-was-used) works like this.

- **What's for several devices is one request to the gateway,** as `/v1/agents/update` is. A client never goes through them.
- **What should also hold for a device that's off is in the shared settings.** It hears those when it's back. An order it
  missed is gone.
- **A list that meh ships with comes from the gateway too,** such as the connectors it knows. In a client it would be as
  old as that client.
- **What a client fetched is a copy.** It may keep one to open quickly, and never has what another client can't get.

- **What the app should have after a restart or without its gateway goes on a `Shelf`** of `meh-client/src/cache.rs`, with a
  name and a limit in bytes. Anything on it may be gone, so always be able to ask again. Never put a key or a secret there.

[`clients-ask-the-gateway.yml`](../rules/clients-ask-the-gateway.yml) lists what a client may have passed on to a worker.
Anything new is refused by the checks. It also names what's still to move to the gateway: take a name out with its move,
and never add one.

## What other services say

Only the gateway asks another service, once for everyone. It looks in the background, with [a job](#a-job), and keeps what
it found in its component, as `components/skills` and `components/github` do. Newest agents still have a `Source` in a
`Kept` and a loop, until they're redone. Workers ask with an `Ask`, and clients hear `News`.

`shared/github.rs` is how anything asks GitHub: `view.github()` has the session and knows how much GitHub still allows.
It doesn't know what a pull request is. `components/github` has those, your repositories, signing in, git for workers, and
which device may see or change what. All of those rules are functions on the settings and the index in its `rules.rs`.

One job looks at all pull requests that are due, since GitHub is asked about 100 at once. After each look, and when a
thread, an app or the session changes, it works out when the next is due. One that's asked for between is looked at by
itself, and everyone who asks meanwhile gets that answer. Of two looks, the one that began later counts.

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
  `Board` in `meh-client/src/board.rs` does this for both apps, with a preview of each setting from its `apply`. When nobody can know what comes of it, such as an update
  or a sign-in, the app shows that it's under way instead. `docs/motion.md` has the rest.

## Where code goes in the gateway

The gateway moves into four folders, one component at a time ([#264](https://github.com/dcramer/meh/issues/264)). Each
uses only itself and what's below it:

| In `mehd/src/gateway` | Has |
| --- | --- |
| **`together/`** | What several components do in a fixed order: starting, taking a device's reports, removing something |
| **`components/`** | One file or folder for each thing the gateway keeps, with its state, rules and tables. It never uses another one |
| **`shared/`** | What several components need. It's made once something goes there |
| **`base/`** | The database, the `Board` with the `Index` and its news, and background work |

What isn't redone is still beside them. It may call into `together/`, and nothing in the folders uses it.
`rules/gateway-calls-go-down.yml` checks all of this.

A component has a `State` that's private to it, and functions that take a `Step` or a `View`. To add one, add its `State`
to `Components` in `save.rs`, and the compiler asks for the rest: each function in `together/` takes `Components` apart
by name. A table is one more step at the end of `STEPS` in `store.rs`. What clients should see gets a field in `Index`, a
kind of `News`, and a line in `Index::apply`.

### A save

`Core::save` is how a component changes anything:

1. The work gets a `Step`. It writes with `tx()`, and says with `change` and `show` what follows in memory and in the
   news. It sees everything as it was before the save.
2. It changes settings with `edit`, and keys, tokens and sign-ins with `secrets()`. Two changes in one save both arrive:
   `settings()` and `secrets()` have what the save did so far.
3. If either changed, the save ends with what follows from that: `State::settle` puts the settings right by themselves,
   `together/fit.rs` lets components drop what's about something gone, and secrets that nothing names go.
4. If anything fails, also at the end, nothing changed on disk or in memory, and nobody heard.
5. Once it's saved, memory changes. Then whoever is out by the settings loses its tokens, streams and link, clients hear
   the news, and `together/follow.rs` tells workers. That only sends.

`Core::act` is a save that somebody asked for: `log` in its `Step` says what they did, and is saved with it. When nothing
changed, nothing is logged.

What a component did elsewhere, such as at GitHub, can't be undone by a save that fails. `Core::note` writes that in the
log, also when the device was suspended meanwhile or the gateway is moving.

`gateway/not_redone.rs` has what else has to happen then, until its component is redone. Its part of the save is `fit`,
which writes with the same `tx()` and says with `after` what follows in memory.

### Removing and replacing

A device goes in one save, whatever removed it: a request, `meh`, or an older app. `together/removal.rs` takes the
components apart by name for it, once for a device that's removed and once for one whose place another takes. So a new
component says what both mean to it. `not_redone.rs` has the same two functions for the rest.

| | Removed | Another takes its place |
| --- | --- | --- |
| **Threads** | Leave the list. One that another device said it has too becomes that one's | Are the new one's |
| **Threads it still has to delete** | Forgotten. Others that may have them have to delete them too | Are the new one's to delete |
| **Notifications** | Go with the threads that leave | Stay |
| **Agents it still has to remove** | Forgotten | The new one has to, unless someone uses them there: it's the same computer |
| **Which projects were made on it** | Forgotten | They were made on the new one |
| **Which projects it brought without a repository** | Stays, or any device could say the repository | The new one brought them |
| **What it said and was asked:** its info, load, models, skills, receipt, how its updates went, sign-ins it began | Forgotten | Forgotten. The new one has its own |
| **Where a connector's key came from** | Stays, without a name for it | It came from the new one |
| **That it was replaced, and by which** | | Kept, so asking twice is answered the same, and asking for one that was only removed isn't |
| **What was used** | Stays | Stays, and a turn that the new one reports again counts once |

Both end the link of the other devices on that computer, so they say again what they have. After a replacement, a thread that
the new one lacks goes only once it has said so: until then all of them stay, however long it's off.

Two devices may have the same thread, such as after a disk was cloned. It's listed for one, and `gateway/copies.rs`
remembers the other's. When the first turns out to lack it, it's the other's at once. A thread that's deleted goes from every
device that has it or is on that computer: `deletions` has a row for each, which ends when that device has done it or says
that it doesn't have the thread.

With `While::ItsTheGateway` it's refused once the gateway moves, before the work runs. That's for all that people ask for.
`While::ItMoves` is for what a device reports, which would be lost otherwise, and for what moving itself writes.

`Keep::ForSure` is on disk when it returns. `Keep::Soon` may be lost with the power, which is fine for what a device says
again. A `View` is for what's never saved: it reads and shows.

### What a device says of itself

A worker says what it has in one `WorkerInfo`: with `Hello` when it connects, and with `Info` when something changed. Each
part has its owner's name and is in the owner's file of types in `meh-link/src/api`: `AgentsThere`, `ConnectorsThere`,
`ProjectsThere`, `ThreadsThere` and `UpdateThere`. What's left is of the device itself, in `devices.rs`. On the wire all of
it is one flat object, so an older worker is still read. A new field goes in its owner's part.

`gateway/reports.rs` makes one save of it: the row in `workers`, and what follows from it, such as which threads are held,
how its update went and that it isn't too old any more. For `Hello` that includes the projects and profiles it brought.
Then there's one more for each thread, and one that can't be saved doesn't stop the others.

`shared/devices.rs` keeps what each worker said, when each app was last seen, and which apps are open. That a device left
is also shown when it can't be saved. What's known of a device goes when the settings no longer have it, in
`Index::apply`, so the gateway and every client drop the same.

### A job

What the gateway does without being asked is a job, and `base/work.rs` runs them all. To add one:

1. Add its `Kind` in `meh-link/src/api/work.rs`, and how many of it may run at once to `most` in `base/work.rs`.
2. Write what it does. It asks without holding anything, then saves. The save looks whether it's still wanted.
3. Want it, wherever `together/start.rs` and `together/follow.rs` lead, and end those that are gone with `keep_only`.
   Wanting it again only changes how often it runs.

```rust
let job = Job { key: Key::new(Kind::Skills, repository), every, last_ms, limit, is_shown: true };
view.work(|work| work.want(job, look));

async fn look(gateway: Gateway, repository: String) -> Did {
    let newest = ask_github(&gateway, &repository).await?;
    gateway.with(|core| core.save(While::ItsTheGateway, Keep::Soon, |step| newest_is(step, repository, newest)))?;
    Ok(Next::Usual)
}
```

| On `Work` | |
| --- | --- |
| **`again`** | Runs it now, or once more after a run that's under way. For when something changed |
| **`now`** | The same for a person who waits. It goes first, and joins a run that's under way. Wait for `ends()` outside of `with` |
| **`keep_only`, `stop`** | Ends those that nothing needs any more, also in the middle. So a job removes what it began when it's dropped, such as half a download |
| **`once`** | Asks something that isn't a job. Whoever asks the same meanwhile gets the same answer. The component keeps it |
| **`at`** | Runs it then. For what a component learned outside of the job, such as when a new sign-in runs out |
| **`hold`** | None of these kinds begins by itself until it's dropped. Renewing sign-ins, ending replaced ones and updating extensions wait like that until an update of `mehd` is known to work, so going back loses none of them |
| **`hold_still`** | None at all begins until it's dropped. For a move. What's under way is stopped, but what must finish is waited for |

A job has one run at a time. One that fails waits a minute, then twice as long each time, up to an hour. `Next` or
`Failed.next` says so when the job knows better. `every` is for while an app is open and while none is, and either may be
never. There's one timer, for the next that's due and at most a minute, since a computer may sleep. Without a job nothing
wakes. `is_shown` puts it in
`Index.work`: whether it's running, if somebody asked for it, when it last did, and what went wrong. After a restart each one is wanted again, with
when it last ran from what was saved.

A component doesn't spawn or sleep: `rules/gateway-work-in-one-place.yml` checks that.

### Settings and secrets

`shared/settings.rs` keeps each device, project, profile, connector, extension and repository of skills as one row, as
clients see it. `gone` has the IDs that were removed, and none of them can come back. A row that can't be read stays, and
so do its secrets, and changing it is refused.

What someone changes is a `Setting` from `meh-link`: `apply` does it to the `State`, or says why not, and `describe` is its
line in the audit log. The gateway does it with `step.set`, and a client does the same to show it before the answer, so both
always agree on what comes of it. A setting with one value, such as a name or a switch, is one more kind of `Change`, which
`POST /v2/settings` takes a list of. What needs more, such as removing a device or adding a connector, is a request of its
component. Saying it twice has to change nothing more, because a client sends it again when it got no answer.

`gateway/changes.rs` has all that older apps need for `/v1/changes`: the signed `Op`, when each setting was last changed, and
the rule that the newest of them wins. It knows only what came by `/v1` since the gateway started. It turns an `Op` into
today's `Setting`, and goes with `/v1`. So does what `http.rs` does for `/v1/index` and `/v1/news`: it puts each extension's
files back in the settings.

`base/secrets.rs` keeps every key, token and sign-in, under a `SecretId`. A `Secret` prints as "a secret", and only
`reveal()` says it. Settings say which are used, so one that's set before its profile or connector waits in memory. Files
with secrets are for your user only, in `private.rs`, and what's deleted is overwritten, also in the log beside the
database.

A sign-in that's removed or replaced goes to `ending`, in the same save, until its service has ended it. So does one that
a component `must_end` because it came too late. A renewed one isn't replaced: it's the same sign-in.

### A request

What a client asks under `/v2` is one type that both sides use. `/v1` goes once every request has one
([#264](https://github.com/dcramer/meh/issues/264)). Until then an old route calls the same function.

```rust
// meh-link/src/api/threads.rs
pub struct PinThread { pub thread: ThreadId, pub pinned: bool }
endpoint!(PinThread: PUT "/v2/threads/{thread}/pinned" (thread), Operate => ());

// any client
client.ask(PinThread { thread, pinned }).await
```

`endpoint!` has the method, the path with the fields that are in it, [the scope](gateway-access.md#what-a-device-may-do)
and the answer. The rest of the struct is in the query for a `GET`, and in the body for others. A request has at most
16 KB, and answers 200, or 204 with nothing to say. For another limit, or 201 and 202, put `MOST` or `MEANS` in braces
after it. A list in a query is one text with commas, with a type that reads it, such as `Periods`. What isn't allowed,
such as periods out of order, is refused by the type.

The gateway answers it in `requests.rs` in its component's folder, with one of these in `routes()`:

| | For | To write |
| --- | --- | --- |
| **`on`** | What the gateway does or knows | `async fn get_usage(gateway: Gateway, caller: Caller, asked: GetUsage) -> Result<UsageKept>` |
| **`file`** | A picture or another file, which can be kept forever under that address | The same, with `File` as the answer. A client gets it with `Client::file` |
| **`live`** | What someone gets as it happens, as server-sent events | `follow_news(gateway, caller, asked, listener) -> Result<Goes>`. What's refused comes before the first event. `Goes` runs until it ends, the client leaves or the device is out. The answer is `Live<News>`, and a client gets it with `Client::follow` |
| **`relay`** | What it only passes on to a device | `Relay`: which device, the order, and words for the audit log. About a thread, `ThreadRelay`: the thread and the command, whose reply has to fit the answer |

`on` does the rest, in `shared/api.rs`. It lets the device in before it reads anything, stays in the caller's trace, and
finishes the work if the caller hangs up. If the device is removed or suspended meanwhile, it hears that and nothing else.
Only a `Member` request is still answered then, since it may be what made the device leave.
What goes wrong is `application/problem+json` with our `code`. `relay` waits 2 minutes, or what `WAITS` says.

Such a function gets at everything with `gateway.with(|core| …)`, and in there with `core.save`, `core.act` and `core.view`. It asks a
device with `gateway.ask_device`, outside of `with`. Only `Access` makes a `Caller`, for a device that has the
scope, so a function that takes one can't be called for nobody.

`together/requests.txt` lists every request with its scope. Tests keep it, ask each one without its scope, and find one
that nobody answers. `MEH_WRITE_TYPES=1 cargo test -p mehd --lib the_list_has` writes the list.

A new component's `routes()` goes in `together/requests.rs`.

### The index and the news

`together/news.rs` answers both, since they're everyone's. Each client has its own place in the last 1024 news, taken in
the same step as the index it starts with, so nothing is missed in between. One that reads too slowly to keep its place gets
everything again. It holds up nobody, and the gateway keeps nothing more for it.

`together/devices.rs` has what follows from a connection, for every component: `connected`, `disconnected`, and `tick` for
what only time changes, such as an update that a device didn't come back from. `tick` runs every 15 seconds, and saves
nothing when nothing changed.

`before_v2` in those braces is for a gateway that's older than `/v2`: `Client::ask` asks it that instead. A request that
`/v1` never had doesn't need one, and then a client says that the gateway needs an update. All of it goes with `/v1`.

### Which models there are

Each worker says which models its agents have, for each profile, after every `Hello` and when that changed. The gateway
keeps it, so it's known while a device is off. `components/agents.rs` makes one list for each profile of what its devices
said, and the newest agent decides. `api/agents.rs` in `meh-link` answers the rest for everyone: `offered` for a new
thread, `offered_on` for one that's on a device, `usual` and `has`. When `has` doesn't know, such as with an older worker,
a thread may still go there. `usual` is the last one used unless `place` refuses it for its model, so only one that
somebody picked for the thread is refused for that. `Menu` in `meh-client/src/models.rs` makes the menu that both apps
draw. With an older gateway they say that nothing is listed yet, and start with the last choice or the default.

### What a connector's tools do

A worker describes the tools when a server lists them, without the connector's keys and never longer than its limits, and
reports only a `sum` of that. After an update it describes the ones it had saved, once it has their keys, without starting
a server. The gateway asks for the rest once, from the device that `place::looked_at_its_tools` names,
and keeps it until the connector goes or its address changes. `gateway/connectors/tools.rs` asks, and
`components/connectors.rs` keeps.

### How a connector is

`components/connectors/state.rs` works out each connector's `ConnectorState` from the settings, the keys and sign-ins
that are there, and what the devices said: how it gets in, what you can do about that, and its trouble. It's in
`index.connectors`, and `News::Connector` says when it changes. An app turns it into words and buttons, and works none
of it out. What only its own page shows, such as each device and the tools, comes from `GET /v2/connectors/{id}`. The
state has a `page`, a mark that changes when that does, so an app asks again only then. What a device says of a
connector is cut and cleaned as it arrives.

### What connectors you could add

`components/connectors/known.rs` is the list meh ships with. `offers.rs` joins it with what each device has set up, which it
asks for when someone looks and keeps in memory for 10 minutes. **You're asked first by what would run:** anything but
exactly a known one with nothing of its own. What a device says of where it's from is only used for words and the order. An
offer's ID has a sum of what it runs, what you were shown and the group it goes to. `adding.rs` asks the device again before it adds one, so nothing is added that
wasn't shown, and saves the connector, its key and where that's from at once. A client sends which offer, never a server.

### Which extensions you have and could add

A setting has what an extension's `plugin.json` says, the mark of its files and the release it came with. The files are in
`packages`, one row for each mark, and `fit` deletes those that no setting names, unless there's a setting it can't read.
They're in memory too, since `with_files` puts them in the settings a worker gets. A client asks for one by its mark, once, and keeps it.

`components/extensions/offers.rs` has what meh offers, as files in the gateway's code, and says how each stands to the one
you have. **Nothing is added that wasn't shown:** an offer's mark is that of all its files, and `keeping.rs` refuses another.
`updating.rs` is a job that `follow` asks for while there's something to update. It saves what wants nothing more than you
agreed to, and leaves the rest to you. The gateway doesn't run extensions, so it reads what one may do and runs with
`meh-proto`, and tests in `meh-extensions` load each offer with the engine.

### Signing in to a connector

Only a client can open a browser, so signing in is two requests, in `components/connectors/sign_ins.rs`. Finishing is a
`once` job: it saves the sign-in, that the connector uses it, and that it takes the place of a key in `Authorization`
together, or none of it. A code works only once, so the gateway remembers for 10 minutes that it was used.

- **`renewing.rs` has a job for each sign-in,** which runs when it's due. Before `mehd` restarts, one that's under way has 10 seconds
  to finish.
- **`unsaved.rs` keeps what couldn't be saved in memory,** and tries again each minute. A renewed one is saved before
  anything else is asked, since the old one is worth nothing by then. One that has no place any more is ended.
- **`ending.rs` has one for each in `ending`,** for at most a day. `still_open.rs` remembers what the service didn't confirm.
- **`to_lend` compares addresses.** A sign-in is only lent to the address it was made for. When a connector gets another
  address, its sign-in is ended.
- **For a move they hold still first,** then the gate closes, then the database is copied. The other way around, one that was
  just renewed couldn't be saved.

`icons.rs` has a job for each website whose icon is missing or old: when a connector is added, and when someone looks at
the page with connectors. An icon is good for a month, and none for a day.

`trying.rs` tries a connector once it's added, signed in to or given a key, and when someone asks. If no project has it yet,
that's on the gateway's own device or another one, but only one that its group allows. A command only runs where threads do.

### What agents did with a connector

The device that made a call keeps it, in `store/connector_calls.rs` beside its threads: the last `calls::MOST` of each
connector, with an error's text but never what was asked or answered. It goes with its thread or its connector. A device
reports only when it made the last one. `GetConnectorCalls` asks the devices when someone looks, says which didn't
answer, and keeps nothing. Phones and workers can't ask.

## What's true of one agent

Claude Code, Codex and Antigravity differ in where they come from, how you sign in, what they call things and how they
run. Each says so in one place on each side, and everything else asks. Nothing else names an agent:
`rules/harness-in-one-place.yml` checks that, for code and for words. What's in an agent's own folder in `mehd/src/harness`
is private, so nothing else can use it.

| | Where | Says |
| --- | --- | --- |
| **`Harness`** | `meh-proto/src/profile.rs` | Its names, who makes it, what it calls its main limit, and other ways to pay it |
| **`OnDevice`** | `mehd/src/harness/`, a file for each | What's true without running it: where it comes from, the oldest version meh can use, its settings, how to sign in and out, which files a session leaves, and what it already has set up |
| **`Runs`** | The same file | What running it takes: starting a thread, its account and models, which of those are older, its skills, checking a key |
| **`Agent`** | `session.rs` in its folder. `translator.rs` turns what it says into events | What a running one does with a message, a question or an interruption, and what it can't do, in `Capabilities` |
| **`About`** | `meh-client/src/harness.rs`, a record for each | What the apps show: ways to sign in, the page it opens, words for its accounts and limits |

To add one, add it to `Harness` and `Harness::ALL`, and the compiler asks for the rest. It also needs a logo in
`meh-app/logos`, a list of what meh may ask of it in `terms.rs` in its folder, and its maker's terms in [terms.md](terms.md).

An account that only one agent takes, such as a ChatGPT plan or a Google Cloud project, is in its `also_takes`. What several
agents share stays in `mehd/src/adapter`.

A default in a trait is what most agents do. When one can tell better, such as which of its models are older, it answers
for itself in its own file.

## What a thread does next

| | Where | Does |
| --- | --- | --- |
| **`next`** | `meh-thread/src/next.rs` | Takes what's known about a thread and says one thing to do: rest, wait, ask its session, line up, start, steer or hold it. No database, clock or process, so each rule is a row in its test |
| **`do_whats_next`** | `worker/actor/deciding.rs` | Gathers what's known, asks `next` and does what it says |

A new reason to start, wait or stop goes in `next`, not where it's done.

## When you should hear of something

The worker says what happened in a thread, and the gateway makes a notification of it.

| | Where | Does |
| --- | --- | --- |
| **`Summary`** | `meh-proto/src/thread.rs` | Says if a thread is unread, and why, from its events |
| **`next`** | `gateway/notifications.rs` | Compares a thread before and after, and says what becomes of its notification. Everything it needs is passed in |
| **`ring`** | `gateway/notifications.rs` | Which ones ring, when, together or by themselves, and on which device |

There's no way to send one. What you should hear of is something the summary says, so it's right after a restart, and
reading the thread takes it away. Clients say when they're used, and what was read.

## What was used

Each step has one job, and knows nothing of the others.

| | Where | Does |
| --- | --- | --- |
| **`Tally`** | `meh-proto/src/tally.rs` | What was used, in all and by model. An adapter puts one on each `TurnFinished` |
| **Ledger** | `store/ledger.rs` | A numbered row for each finished turn, written with it. Rows outlive their thread. It gets a new ID whenever its database changes shape, so one that's put back after a failed update is told apart |
| **Handing over** | `desk/usage.rs` | Asks the gateway which number of its ledger it has, and sends what came after. A new gateway, ledger or device ID gets everything |
| **`Book`** | `gateway/components/usage.rs` | Has each turn once, by its thread and `seq`, so one that's sent again replaces what it was. It adds up over a connection of its own, so a long question doesn't hold up what comes in |
| **`Statistics`** | `meh-client/src/usage.rs` | What the gateway last said, on a `Shelf` |

To count something new, add it to the ledger's row. To ask something new, ask the `Book`. Nobody else adds up: apps ask
`GetUsage`, and `GetThreadUsage` for the bottom of a thread's overview. Whether money shows is up to
`Account::pays_per_use`, and `billed` in `meh-client/src/usage.rs` is where apps ask that.

## How busy each device was

| | Where | Does |
| --- | --- | --- |
| **Measuring** | `load.rs` | CPU, memory and disk every 15 seconds, and each thread's memory once a minute. `desk/janitor.rs` measures folders once an hour |
| **Handing over** | `desk/load.rs` | Sends each moment of 15 minutes, and what each thread uses, once a minute. Folders only when they changed. A moment waits in memory until the gateway has it, for a day at most |
| **`Store`** | `gateway/store/measured.rs` | The last 24 hours of each device, and the last numbers for each thread. They go with the device |
| **`Reports`** | `meh-client/src/load.rs` | What the gateway last said, on a `Shelf` |

How busy a device is right now is a `Report::Load`, which everyone hears as `News` and forgets once the device is off. An
app that shows a device's page asks `GET /v1/workers/{worker}/load` for the rest. The worker still has what it measured
last, for the memory on a thread's overview.

The moment under way is sent again each minute. The gateway has each moment once, takes its latest CPU and keeps the most
memory, so sending one twice changes nothing.

## When a turn has to wait

A worker puts off its new turns for an update or its limit of agents, and says so in its `WorkerInfo`. The gateway writes
`held` on each `Summary` it's about, so every client shows the same wait, also with an older worker.

Messages stay in the worker's database, never on the gateway. While a worker starts again for an update, the gateway
holds requests for its threads in memory, in `gateway/restarting.rs`, and answers once the worker has saved them. If the
gateway stops too, there's no answer, and the app that sent it still has it.

## What clients do on purpose

These look like the gateway's job, and aren't:

- **Setting up a device,** through SSH, WSL or a command. There may be no gateway yet.
- **Moving between two gateways.** They don't know each other, and the app is let in to both. It introduces them, and they
  do the rest.
- **Opening the browser to sign in,** and catching the way back. The gateway or the worker keeps the sign-in, never the app.
- **Updating itself,** and bringing the `mehd` that came with it.
- **Running an extension's view.** It adds to the app, so it runs in it. [extension-views.md](extension-views.md#where-it-runs) says why.
  Its program runs on workers, and [extensions.md](extensions.md#who-decides-what) says who decides what about that.
- **Speech to text,** so what you say stays on the device. Which models there are, where they come from and how words go into
  a draft is in `meh-client/src/speech.rs`. `meh-speech` listens: a program beside the desktop app, a library in the iPhone
  app.
- **Keeping a message that couldn't be sent.** The gateway never got it, so only the app can send it once it's back, or
  say why it didn't. Both apps have the outbox of `meh-client/src/outbox.rs`, and `Board` sends what's in it.
- **Sending settings in order.** The queue in `meh-client/src/settings.rs` sends one, waits for the answer, then sends the
  next. When no answer comes, it goes again. It's in memory, and starts over with another gateway. What the app changes by
  itself, such as that a device it set up is yours, isn't sent to a gateway that's too old for it, and nobody hears of it.
- **Keeping an answer until it's known to have arrived.** It's sent once. When the app can't tell what came of it,
  `meh-client/src/answers.rs` looks for it in its thread. If it isn't there, what you typed goes back in the message box.
