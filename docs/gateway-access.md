# Who the gateway lets in

A new way to lock a device out needs a way back that fits these rules.

## Rules

1. **Whoever is at the gateway is you.** A code made on its own computer, with `meh setup code`, always gets a new app in.
   It's the last way back, so nothing may depend on having a client.
2. **A device in doubt can't clear itself** or anyone else, and lets nobody in or out. It can always leave.
3. **Being away isn't suspicious.** Keys, receipts and the certificate never run out.
4. **A guess never locks anyone out. Proof may.** A key in two places is proof. A new network is a guess, so it only asks.
5. **Whoever is locked out sees why,** and what to do next.
6. **An old device can always connect,** because that's how it gets its update.
7. **The gateway decides what a device may do,** by the kind it let in and what somebody turned off for it, never by what the
   device says.

## What a device may do

Each request needs one scope. `Role::scopes` in `meh-gateway/src/shared/access.rs` is the table:

| | `read` | `operate` | `manage` | `admin` | `work` | `install` | `member` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **Desktop app** | Yes | Default on | Default on | Default on | | Yes | Yes |
| **Script** | Yes | Default on | Default on | Default on | | | Yes |
| **Phone** | Yes | Default on | Default on | Default off | | | Yes |
| **Worker** | | | | | Yes | | Yes |
| **The gateway's own device** | Yes | Yes | Yes | Yes | Yes | Yes | Yes |

A request's scope goes by the worst it can lead to. Take the first that covers it:

| Scope | For |
| --- | --- |
| **`read`** | Seeing what isn't a secret, and what a client says about itself, such as when it rings |
| **`operate`** | What an agent could do in a thread, starting and cancelling included, and a new project or space. It loses no thread for good |
| **`manage`** | The accounts, agents, skills and speech words that are there: signing in, installing and updating meh's agents, turning skills on, approving their new versions, and editing names and words for speech to text. It brings no command of its own |
| **`admin`** | Everything else: whatever runs a command that somebody chose, sends data elsewhere, lets a device in, changes what a client may do, moves the gateway, picks the update channel or deletes a thread |
| **`work`** | Running threads, over `/link/`, and calling their connectors, over `/mcp` |
| **`install`** | Uploading local builds over `/v2/builds*` |
| **`member`** | Leaving, updating itself, and the index. A worker sees only its own threads there |

- **The first four stay broad.** Each of the things in `admin` leads to all the others: a connector's command runs as you and can read every
  key. Splitting it would only look safer.
- **What somebody changed is kept as a list** of client scopes in `Device.may`, and none that isn't in it is given. A fifth has to say in
  a database step which of those devices get it. Without a list, a device has what its kind usually has.
- **Which projects a client sees isn't a scope,** and would be a field of its own.
- **A phone starts with `admin` off** since it's easier to lose, and any client's `operate`, `manage` and `admin` scopes can be turned on or off. Only trusted interactive apps (desktop or phone) with `admin` on can vouch for new devices or settle trust questions.
- **A request doesn't compile without a scope.**
- **What also depends on how things stand** is `beyond_doubt`, `not_itself` or `not_the_gateway`, beside the table.
- **`meh` is a client,** so on a worker it needs an app's or a script's key. `cli/gateway_client.rs` picks it.

## What a worker may do

Its agents ask through it, so its key can ask the same without them. `workflows/for_agents/authorization.rs` and
`components/github/rules.rs` check that against the shared settings, never against what the worker says of itself:

- **Only projects its group allows.** For the rest, there's no such thread. Without a group that's every project.
- **It starts, stops, renames and archives threads below its own,** answers only what one directly below it asks, and writes to
  others only as one of its own.
- **Through the gateway, meh's own git fetches and pushes only its projects' repositories,** and only branches that start with `meh/` and belong to one of that worker's own threads.
- **It calls a connector only for a thread of its own,** if the project has it. `components/connectors/serving.rs` checks each
  request, and the gateway keeps the key.
- **An extension's command reaches only the account's hosts,** for a thread of its own, while the extension is on, used in that
  project, signed in and the same version. `components/connectors/service_proxy.rs` checks each request, and adds the sign-in there.
- **GitHub's `gh` can do all that the sign-in can,** in any repository. So a device in a group gets none from meh until
  GitHub is turned on for that group or one of its projects.
- **For the panel, it changes a pull request only right after a client clicked exactly that,** once.
- **For a Space, it reads context or files only for that Space, its subthreads, or its automation runs in the same group,** and updates a Space only from an unsandboxed, non-unattended Space thread or subthread.

When it joins, it brings its history. A profile counts if it signs in by itself, never one whose key the gateway has. A
project it brings later is listed without a repository until a client adds that.

**Which computer it's on is a hint, not proof.** Somebody is asked, and `ReplaceDevice` needs a client beyond doubt, the same
computer and the old one off.

## When a device is in doubt

| | With another app | It's your only client |
| --- | --- | --- |
| **One no trusted desktop app added joins** | The others ask if it's yours | It asks you |
| **A key is in two places** | The others ask: **Block** or **Ignore** | It offers **Remove…**, which cuts off both. Then connect again |
| **A client is blocked** | Unblock it on another computer | `meh device unblock` on the gateway, or connect again |
| **A client is lost** | Remove it in another | `meh device remove` on the gateway |
| **Only one nobody vouched for is left** | | It stays in doubt. The next app connected at the gateway is trusted, and asks about it |

A code that a device made doesn't count while there's a question about it. A worker two weeks behind isn't in doubt: it
gets no new threads until it's updated, after an hour to do so.

**To add a doubt:** a name in `TrustAlert`, a call to `raise` in `meh-gateway/src/shared/devices.rs`, and its words in
`meh-client/src/device_alerts.rs`. The gateway works out what can be answered, in `components/members/questions.rs`. What notices
something reports a fact, and neither asks nor suspends. What a device only lacks, such as a sign-in, is a kind of
`About` there. After every save, `workflows/sync.rs` cuts off whoever is out, whatever did it.

## What this doesn't cover

- **Somebody on the gateway's computer** can read every key.
- **An agent that uses its device's key** looks like the device: everything, if an app or script has its key there too.
- **A worker still gets** all shared settings, the keys of the profiles and commands its projects use, and agents on other
  workers in the same projects. If the gateway runs one of those, that leads to every key.
- **A worker says itself** which project its threads are in, and which repository belongs to one that was added without.
- **What a copied key did before it was noticed.** `meh audit` lists it.
