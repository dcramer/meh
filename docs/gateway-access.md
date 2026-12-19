# Who the gateway lets in

The gateway alone decides which devices get in, which are cut off and what one has to do first. This has the rules for
that, what they come to in each situation people get into, and where it is in the code. Read it before changing any of
it. A new way to lock a device out needs its row here, with the way back.

## Rules

1. **Whoever is at the gateway is you.** A code made on the gateway's own computer (`meh setup code`, or the app when the
   gateway runs beside it) always gets a new app in. It's the last way back, so nothing may depend on having a client.
2. **A device in doubt can't clear itself,** or anyone else, and lets nobody in or out: it makes no codes, and suspends,
   resumes, removes and replaces no other device. It can always leave.
3. **Being away isn't suspicious.** Keys, receipts and the gateway's certificate don't run out after a week or a year.
4. **A guess never locks anyone out. Proof may.** A key in two places is proof. A new network is a guess, so it may only
   ask.
5. **Whoever is locked out sees why,** and what to do next.
6. **An old device can always connect,** because that's how it gets its update.
7. **The gateway decides what a device may do, never the device.** It goes by the kind of device it let in, and a code can
   be for one kind only.

## What a device may do

Each request needs one scope, and a device has those of its kind. The table is `Role::scopes` in
`gateway/shared/access.rs`:

| | `read` | `operate` | `admin` | `work` | `app` | `member` |
| --- | --- | --- | --- | --- | --- | --- |
| **Desktop app** | Yes | Yes | Yes | | Yes | Yes |
| **Script** | Yes | Yes | Yes | | | Yes |
| **Phone** | Yes | Yes | | | | Yes |
| **Worker** | | | | Yes | | Yes |
| **The gateway's own device** | Yes | Yes | Yes | Yes | | Yes |

| Scope | For |
| --- | --- |
| **`read`** | Reading threads, [chats](../web/site/src/content/docs/docs/new-thread.mdx) too, the index and what was used |
| **`operate`** | Starting and answering threads, and starting a new project. Nothing that loses work for good |
| **`admin`** | Everything else: devices, keys, settings, files and screens |
| **`work`** | Running threads over `/link/`. What [an agent needs](#what-a-worker-may-ask) is asked there too |
| **`app`** | Choosing the gateway, and agreeing that an extension's code may run. Only for somebody who sees the desktop app |
| **`member`** | Any device that's let in: leaving, updating itself, and the index. A worker gets only its own threads of that |

`ticket` and `anyone` are for who isn't a device yet: signing in and joining with a code.

A phone is easier to lose than a computer, so it manages nothing. It can start a new project just as the desktop app
does, with a path and files to commit too, and look at what's at that path first. An agent it writes to could do as much
already. It can't add a repository that's already there, or ask a worker anything else. Which skills there are, it asks the
gateway, which asks the agent. It can't say whether a device is yours either, and doesn't count as another client when
your only app is in doubt. Someone with only a phone does the rest at the gateway, with `meh setup code` and `meh device`.

A request is let in in this order: its token, whether this is still the gateway, whether the device is suspended, and the
scope. `Access::admits` does the last three, before the body is read. For `/v2`, each request says its scope beside its
path in `meh-link/src/api`, and doesn't compile without. All of them are listed in
[`requests.txt`](../crates/mehd/src/gateway/together/requests.txt). For `/v1`, `gateway/access.rs` says which scope a
request needs, and then what's in it, for what's sent to a thread or a worker. Signed changes from older apps are checked
in `gateway/changes.rs`. A request that isn't listed there needs `admin`, so it's closed to phones and workers until somebody opens it, and
a new thread command won't compile until somebody decides. `Core::save` asks again whether this is still the gateway. Only
what a device reports, and what the gateway changes as it moves, is saved then too.

What also depends on how things stand is a function in `gateway/shared/access.rs`:

| | Asked before |
| --- | --- |
| **`beyond_doubt`:** there's no question about who asks | Answering one, making or taking a code, and suspending, resuming, removing or replacing another device |
| **`not_itself`:** it's about another device | Answering a question, suspending and resuming |
| **`not_the_gateway`:** it isn't about the gateway's own | Suspending, resuming, removing and replacing |

Whoever is at the gateway is you, so its own device is never in doubt. It can set keys and answer questions too.

`meh` is a client, so on a worker it needs a client's key: the app's, or a script's in the same folder. Without one it
shows how the worker is doing and updates it. `cli/reach.rs` picks the key.

## What a worker may ask

An agent's tools ask through its worker, so a worker's key can ask the same without an agent. `may_ask` in
`gateway/its_projects.rs` and `rules.rs` in `components/github` check that against the shared settings, never against what
the worker says about itself:

| | Only |
| --- | --- |
| **Threads, devices, profiles, search, commits** | Of projects its [group](../web/site/src/content/docs/docs/profiles.mdx) lets it have. For the rest, there's no such thread |
| **Start a thread** | Below one of its own, in the same project |
| **What a thread used** | Its own threads, and what ran below them |
| **Write to a thread** | As one of its own threads. It can interrupt one too, and nothing else |
| **Fetch and push** | Repositories of its projects, and branches that start with `meh/` |
| **Pull requests** | It reads those that go into or come from a repository of its projects, and opens those that come from one. A repository renamed on GitHub counts under both names |
| **Change one** | Right after a client clicked exactly that, once. `components/github/clicks.rs` remembers the click for 2 minutes |

A worker without a group may have every project, so groups are what makes this tight. A project that was removed is for
none that has a group.

## What a worker's word is worth

A worker brings its history when it joins, and reports what it has. What that gives it:

| It says | Counts |
| --- | --- |
| **A profile** | If the worker signs in to it by itself. Never an API key or a ChatGPT account, whose secret the gateway has |
| **A project or profile that's new here** | In the worker's own group, if it has one |
| **A new project's repository** | If the worker brought it when it first linked, before it had a group. Any other project is listed without a repository, and a client has to add that. `brought_by` has those |
| **The repository of a project without one** | Once, if the project is for it. Never for chats, or one that the gateway knows only other groups' projects have |

Which computer it's on is only a hint. It makes the app ask whether a new device is one you had, and a client beyond doubt
has to say so with `ReplaceDevice`. The gateway refuses that unless both are on the same computer and the old one is off.
The new one gets the old one's group in the same save as its threads, so it's never in between. `brought_by` stays with
the computer: the new one has it from then on, and it's kept when a device is removed.

A worker that's updated or comes back reports all of it again, but by then the gateway has it. The gateway's own device can
bring its history at any time.

## When a device comes back

| | What happens | Held by |
| --- | --- | --- |
| **A laptop was closed for a week,** and the gateway is on another computer | It finds the gateway where it last was, checks its certificate, signs in with its own key and catches up. Nobody is asked anything | `a_gateway_that_moved…`, `whatever_shares_a_key_file…` |
| **The gateway got another address meanwhile** | With Tailscale, nothing changes. Without: **Change address** in the app, `meh setup join <address>` on a worker. Only the gateway it paired with is accepted there | `a_gateway_that_moved_is_found_at_the_address_someone_types`, `joining_again_brings_a_device_back…` |
| **A worker was set up again,** and has a new key | It joins as a new device, and the app asks if it's the old one. If you say so, it takes its place with all its threads. The old key no longer works, so if that comes back after all, it's let in only as another new device, with the threads the first lacks | `components/members/tests/replacing.rs` |
| **A worker was off for a month** | It connects, and has an hour to update by itself. If it hasn't by then, it takes no new threads or messages until it has, and the app says so | `a_device_that_was_off_gets_an_hour…` |
| **Its app was off for a month** | It connects and updates like any app. There's no limit for apps, phones or scripts | |
| **The closed laptop is the gateway** | Threads elsewhere carry on, but no client can see or start any. The gateway belongs on what stays on | |

## When a device is in doubt

| | With another app | It's your only client |
| --- | --- | --- |
| **A device you didn't add joins** | The others ask if it's yours | It asks you |
| **A key is in two places** | The others ask: **Suspend** or **Ignore** | It says so itself and offers **Remove…**, which cuts off both copies. Then connect again, with a new key |
| **A client is suspended** | Resume it in another | `meh device resume` on the gateway, or connect again |
| **A client is lost or stolen,** a phone too | Remove it in another. A lost phone could only use threads and start new projects | `meh device remove` on the gateway |
| **Every client is gone, and one that nobody vouched for is left** | | It stays in doubt. The next app you connect at the gateway is trusted, and asks you about it |

With one computer for everything, **Connect again** needs no code: the gateway is right there.

A code that a device made doesn't count while there's a question about it. Whoever has a stolen key can't let another device in or keep yours out once there's a question about it, but still uses
threads and keys until somebody suspends it.

Held by `your_only_app_gets_a_new_key_from_the_gateway`, `a_device_in_doubt_lets_nobody_in_or_out_but_can_leave`, `a_thief_isnt_trusted_once_your_only_app_is_gone`,
`a_device_is_new_until_one_you_had_says_its_yours` and `only_a_client_beyond_doubt_suspends_and_resumes`.

## How it asks and acts

When something may be wrong with a device, there's one way to say it and one way to act on it, whatever noticed it.

| | Where | Does |
| --- | --- | --- |
| **`Concern`** | `meh-link/src/concern.rs` | Names what there is to ask about a device |
| **`Gateway::raise`** | `gateway/concerns.rs` | Keeps it in the shared settings until it's answered, and logs it. Only the gateway raises one |
| **`Suspended`** | `meh-link/src/shared.rs` | A setting, which also settles the device's questions. It doesn't know who asked, or care why |
| **Being out** | `gateway/together/follow.rs` | After every save, ends the tokens, streams and link of each device that isn't there or is suspended. Whatever did that can't forget it |
| **Words and answers** | `meh-client/src/asks.rs` | The line, the detail, the notification, and what to choose from |

What notices something reports a fact, and neither asks nor suspends by itself. `gateway/receipts.rs` notices a copied
key, and `gateway/ages.rs` a worker that's too far behind. A new concern is a name in `Concern`, a call to `raise`, and
its words. It won't compile without the words. The apps draw whatever is there, and an older app says that something
needs a look.

A device can't answer a question about itself, or decide about another device while it has one. `Outdated` is no question: it's
over once the device is updated, and until then `Device::takes_threads` is false.

A `Concern` is a doubt about a device, and one that has any can't act for others. Something it only lacks, such as a
sign-in, isn't a doubt. `asks.rs` shows both in the same places, as an `Ask`:

| `About` | Where it comes from | Over when |
| --- | --- | --- |
| `Concern` | The shared settings, where the gateway keeps it | Someone answers, or it stops being true |
| `SignIn` | `place::sign_ins_wanted`, from what each worker says in `own_sign_ins` | Someone signs in there, or it runs no threads |

To ask about something else a device lacks, add a kind to `About`. It won't compile without its words and answers, and
the sidebar, **Settings > Devices** and notifications draw it from those.

A connector or profile that needs you says so in its own state.

## What this doesn't cover

- **Somebody on the gateway's computer** can read every key. Only [sandboxes](../web/site/src/content/docs/docs/sandbox.mdx)
  will help, and only against a tricked agent.
- **An agent that uses its own device's key there** looks like the device. It can do what a worker may, or everything if
  an app or script has its key there too.
- **What a worker may do is still a lot.** It gets all shared settings and the keys its projects use, and can write to
  agents on other workers in the same projects. If the gateway runs one of those, that leads to every key it has. It
  also says itself which repository a project you added without one has, which project its threads are in, and which pull
  request a thread's panel shows. For a project that was started new in meh, only the device it was made on can say its
  repository, for as long as you have that device.
- **What a copied key did before it was noticed.** It could let devices in and vouch for them, and nobody is asked about
  those again. `meh audit` on the gateway lists them.
- **Suspending by itself** isn't built. When it is, rule 4 holds for the only client too: a key in two places is proof,
  and the gateway is the way back.
