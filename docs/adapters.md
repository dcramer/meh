# Adapters

An adapter is a program that lets meh run an agent it does not have built in. An extension bundles the adapter, and meh talks to it
over the protocol on this page. For working examples, see `extensions/pi` (a full adapter) and
`crates/mehd/tests/all/adapted/agent.mjs` (the smallest adapter that passes every test).

The extension's manifest (`plugin.json`) declares how to launch the adapter, where to download the agent's own binary, and how
accounts work; that schema lives in `crates/meh-proto/src/extension/agent.rs`. A test in
`crates/mehd/src/harness/adapted/protocol/tests.rs` parses every JSON block below against meh's wire types, so the examples stay in
sync with the code.

## What an adapter runs for

meh starts the adapter on the thread's device—inside the thread's sandbox if the thread runs in one. meh and the adapter exchange
newline-delimited JSON-RPC 2.0 messages over standard input and standard output (one JSON object per line). Everything the adapter
writes to standard error goes to meh's log. The examples below omit `"jsonrpc": "2.0"` and `"id"` for brevity.

The `MEH_FOR` environment variable tells the adapter why meh started this process:

- **`session`:** run one thread's conversation. meh sends `start` first.
- **`probe`:** answer standalone queries without a conversation, such as listing models or checking an old session's files. meh
  sends `open` first.

When standard input closes or the adapter receives `SIGTERM`, the adapter must exit and stop any child processes it started.

## Which protocol to write for

The extension's manifest names the highest protocol version the adapter supports, and meh repeats that number in `start` and `open`.

- **Protocol 1** supports agents that run only with a provider API key. It shipped in meh 0.2.0, so its field and method names
  never change.
- **Protocol 2** adds agent sign-ins, local device accounts, plan limits, and resumed-session context. Specifically, it adds `pays`,
  `title`, and `before` on `start`, `pays` on `open`, the `who` and `limits` requests, `who` in `start`'s result, and the `limits`
  and `paused` notifications.

meh may add new fields to any request in the future. Ignore unknown fields rather than failing.

## A turn from start to end

Here is the message sequence for a single turn in which the agent runs one tool:

1. meh sends `start`, and the adapter replies with the session ID, its capabilities (`can`), and (when using `pays`) who is paying
   (`who`).
2. When using `pays`, meh sends `who`. Then it sends `say` with the user's message, and the adapter replies `{}` once it has
   accepted the message.
3. The adapter sends `turn_began`, then `heard` once the agent has taken the message into its conversation.
4. As the agent generates text, the adapter streams chunks with `writes` and then sends the completed message with `wrote`.
5. When the agent runs a tool, the adapter sends `step` with `"status": "running"`, and another `step` with `"status": "done"` or
   `"failed"` when the tool finishes.
6. After the tool finishes and before asking the model again, the adapter sends meh a `between_steps` request and waits for the
   reply so meh can deliver any waiting `steer` message.
7. After each model response, the adapter sends `used` with token counts and timing.
8. When the turn finishes, the adapter sends `turn_ended`, and then `rests` once it is idle and safe to stop.

While no turn is running, meh ignores turn-scoped notifications: `turn_ended`, `cut_off`, `used`, `writes`, `wrote`, `thinks`,
`step`, `asks`, `paused`, and `blocked`. While a turn is already running, meh ignores a duplicate `turn_began` without
discarding what was already observed.

## Who pays, and saying who is signed in

Every `start` request—and every `open` request that needs an account—passes either `provider` or `pays`, never both. An adapter must
use only the payment method meh passes in that message. If that key or account does not work, refuse the request; never fall back to
another key or login found on the device.

### A provider API key

When `provider` is present, meh has opened a local proxy for that provider. `provider.apis` maps each API kind to a local URL, and
`provider.word` is a temporary token to send as the API key. meh holds the real key and substitutes it at the proxy. Both the URL
and `word` are valid only for the lifetime of this adapter process.

### A signed-in account

When `pays` is `{"signed_in": ...}`, the account's credentials live in `keeps_in`—unless `pays.signed_in.folder` is set, in which
case they live in that folder instead (this is how a sandbox receives a separate sign-in). meh does not set the manifest's
`home_env` variable for the adapter process itself; pass that folder to the agent's own program (through `home_env` or flags) so no
other login on the device can be picked up. If the program would keep its conversations there too, link its sign-in file into
`keeps_in` and pass `keeps_in` instead: meh only finds conversations there.

### A local device account

When `pays` is `{"local": ...}`, the thread uses an account already configured on the device, such as a cloud login or a local key.
`way` is one of the keys declared in the manifest's `local.accounts`, or omitted when meh is probing to discover which account the
device has. `on_a_plan` is `false` when usage is billed per request.

### Reporting who is paying

Whenever `pays` is set, the adapter reports who is actually paying—both in its reply to `start` and whenever meh sends `who`. In a
session, meh calls `who` before every `say`; in a probe, meh calls `who` to inspect accounts and before `ask` or `limits`. meh
only proceeds if that is the account of the thread's profile, which is the plan or key someone chose for the thread. If nobody is
signed in, `"who": null` and refusing `start` with code `1` lead to the same: meh asks someone to sign in.

A `who` value is one of:

- `{"signed_in": {"email": …, "plan": …, "organization": {"id": …, "name": …}}}` — omit any field the agent does not know. Either
  `email` or `organization` is required unless the manifest sets `single_account: true` or the adapter is running inside a sandbox.
- `{"local": "ACME_TOKEN"}` — using a key declared in the manifest's `local.accounts`.
- `null` — when nobody is signed in. In replies to `who`, the `"who"` property itself must always be present even when `null`.

When paying with `provider`, meh does not ask `who` and ignores `who` in `start`.

## Requests and replies

### In a session (`MEH_FOR=session`)

#### start

Opens a new or resumed conversation. `program` is the path to the agent's binary, `folder` is the thread's working directory, and
`keeps_in` is the directory for everything the adapter stores. Threads sharing an account share `keeps_in`, while a sandbox gets its
own. `servers` lists every MCP server the agent may use (always including meh's own `"meh"` server), and `skills` lists the skill
directories it may load; do not load any other MCP servers or skills from the machine.

From the project itself, the agent must read `AGENTS.md` and the skills in `.agents/skills`. If it does not do that on its own, the
adapter has to hand them over. An extension cannot name other files or folders for this.

When `session` is set, resume that conversation or refuse with code `2` if it no longer exists. In protocol 2, a resumed `start`
also includes `before`. Its `used` is what meh has already counted for this conversation, for an agent that only reports running
totals: subtract it before you send `used`. Its `plans_nothing` is what the adapter last sent.

```json
{"method": "start", "params": {
  "protocol": 2,
  "program": "/home/dana/.meh/agents/acme/acme",
  "folder": "/home/dana/shop",
  "keeps_in": "/home/dana/.meh/kept/acme",
  "session": "0b1e6f2c-6a39-4d57-9a3e-5b7c1f0d2e44",
  "choice": {"model": "acme-1", "effort": "high"},
  "pays": {"signed_in": {"folder": "/home/dana/.meh/accounts/acme"}},
  "servers": [{"name": "meh", "command": "/home/dana/.local/bin/mehd", "args": ["mcp"], "environment": {"MEH_RUN": "r1"}}],
  "skills": ["/home/dana/.meh/skills/review"],
  "title": "Fix the cart",
  "before": {"used": {"input": 1200, "output": 300, "cache_read": 0, "cache_write": 0}, "plans_nothing": true}
}}
{"result": {
  "session": "0b1e6f2c-6a39-4d57-9a3e-5b7c1f0d2e44",
  "can": {
    "steer": true, "steers_at_once": false, "names_threads": false,
    "says_when_blocked": false, "runs_in_the_background": false, "moves_to_background": false
  },
  "who": {"signed_in": {"email": "dana@acme.dev", "plan": "Pro"}}
}}
```

A session ID must be 1 to 200 characters with no control characters. Make it at least 16 characters (such as a UUID) so meh can
later verify and delete its files through `files`.

Every flag in `can` defaults to `false` if omitted:

- **`steer`:** the agent can accept a `steer` message while a turn is running.
- **`steers_at_once`:** the agent can accept a `steer` message mid-step, not only between steps.
- **`names_threads`:** the adapter sends `named` with a thread title.
- **`says_when_blocked`:** the adapter sends `blocked` when a model refuses for safety. Without this flag, meh does not count safety
  refusals.
- **`runs_in_the_background`:** the adapter reports background tasks with `background`, `background_said` and `workflow`.
- **`moves_to_background`:** the adapter handles `move_to_background`.

#### say

Starts a turn with a user message. `message` is meh's ID for this message, which you later echo in `heard` or `dropped`. `content`
is a list of blocks. The example has the three most common: text, an image, and a link to a file. A block can also be `audio`, or a
`resource` with the file's own text or data. `choice` sets the model and effort from this turn onward.

Reply `{}` within 60 seconds once the message is accepted; if `say` times out, meh treats the message as unsure (code `5`).

```json
{"method": "say", "params": {
  "message": "m1",
  "content": [
    {"type": "text", "text": "Why is the cart empty?"},
    {"type": "image", "mime": "image/png", "data": {"base64": "iVBORw0KGgo="}, "name": "cart.png"},
    {"type": "resource_link", "uri": "file:///home/dana/shop/cart.log", "name": "cart.log"}
  ],
  "choice": {"model": "acme-1", "effort": "high"}
}}
{"result": {}}
```

#### steer

Adds a message to the turn currently running. meh sends `steer` only when `can.steer` is `true`, and waits up to 60 seconds for `{}`
(treating a timeout as code `5`).

```json
{"method": "steer", "params": {"message": "m2", "content": [{"type": "text", "text": "Only on phones."}]}}
{"result": {}}
```

#### give_back

Asks the adapter to cancel a queued message before the agent reads it. Reply `true` only if you are certain the agent will never
read that message, `false` if the agent has already read it, or `null` if you cannot tell. If you reply `true`, do not send `heard`
or `dropped` for that message later.

```json
{"method": "give_back", "params": {"message": "m2"}}
{"result": {"given_back": true}}
```

#### stop

Stops the current turn. Reply `{}` within 10 seconds, or meh terminates the adapter process. Still send `turn_ended` with
`"how": "stopped"` once the turn has stopped.

```json
{"method": "stop", "params": null}
{"result": {}}
```

#### stop_task

Stops one running background task by its `task` ID. Reply `{}` within 10 seconds.

```json
{"method": "stop_task", "params": {"task": "t1"}}
{"result": {}}
```

#### move_to_background

Only sent when `can.moves_to_background` is `true`. Moves a blocking command into the background so the agent can read a waiting
message right away. Reply with `has_moved: true` if a command was moved, or `false` if nothing was waiting.

```json
{"method": "move_to_background", "params": {}}
{"result": {"has_moved": true}}
```

#### answer

Delivers the user's reply to a question the adapter sent with `asks`. `question` is the ID the adapter gave in `asks`, and
`message` is meh's ID for this answer. `answer` is text: one of the choices, or what someone typed instead. Send `heard` with that
`message` ID once the agent has received the answer.

```json
{"method": "answer", "params": {"message": "a1", "question": "q1", "answer": "Phones only"}}
{"result": {}}
```

#### who

Asks which account is paying right now. Re-check the account each time rather than returning a cached result. Reply within 20
seconds in a session (60 seconds in a probe), and always include the `"who"` field.

```json
{"method": "who", "params": {}}
{"result": {"who": {"signed_in": {"email": "dana@acme.dev", "plan": "Pro", "organization": {"id": "o1", "name": "Acme"}}}}}
```

#### between_steps

The only request the adapter sends to meh. Send `between_steps` after each tool step finishes and before asking the model again.
While meh holds this request, it may send `steer` with a waiting message. meh always replies with `null` within 2 seconds.

```json
{"method": "between_steps"}
{"result": null}
```

### In a probe (`MEH_FOR=probe`)

The adapter must reply to every probe request within 60 seconds. A probe also handles `who`, just like a session.

#### open

Initializes a probe with the same program, `keeps_in`, and payment details as `start`, without a working directory or conversation.
When meh starts a probe only to inspect or delete an old session (`what_it_heard` or `files`), it omits both `provider` and `pays`;
the adapter must still handle `open` and answer those requests.

```json
{"method": "open", "params": {
  "protocol": 2,
  "program": "/home/dana/.meh/agents/acme/acme",
  "keeps_in": "/home/dana/.meh/kept/acme",
  "provider": {
    "id": "openrouter", "name": "OpenRouter",
    "apis": {"chat_completions": "http://127.0.0.1:40123/api/v1"},
    "word": "w-3f1c",
    "models": [{"id": "acme/one", "name": "One", "apis": ["chat_completions"], "efforts": ["low", "high"], "sees_images": true}]
  }
}}
{"result": {}}
{"method": "open", "params": {
  "protocol": 2,
  "program": "/home/dana/.meh/agents/acme/acme",
  "keeps_in": "/home/dana/.meh/kept/acme",
  "pays": {"local": {"way": "ACME_TOKEN", "on_a_plan": false}}
}}
{"result": {}}
```

#### models

Returns up to 5,000 models available to pick with this account or key. Only `id` and `name` are required.

```json
{"method": "models", "params": {}}
{"result": {"models": [
  {"id": "acme-1", "name": "Acme 1", "description": "For hard work", "efforts": ["low", "high"], "default_effort": "high", "is_default": true, "is_older": false}
]}}
```

#### ask

Runs a single prompt without saving a conversation, and with no tools, or none that can change anything. meh uses `ask` for short
tasks such as generating a thread's title.

```json
{"method": "ask", "params": {"text": "A title for: why is the cart empty?", "choice": {"model": "acme-1"}}}
{"result": {"text": "Empty cart"}}
```

#### limits

Returns current plan usage, or `null` if the agent cannot check limits. Always include the `"limits"` field. meh never calls
`limits` for a provider API key.

```json
{"method": "limits", "params": {}}
{"result": {"limits": [{"window": "week", "used_percent": 12}]}}
```

#### what_it_heard

Checks which of the listed `messages` IDs are present in the stored log for `session`, or refuses with code `2` if `session` is
gone. Set `knows_all` to `true` only if every requested ID missing from your reply was definitely never heard. `last_known` is the
last message ID meh knows was heard, so you can scan long logs starting from there.

```json
{"method": "what_it_heard", "params": {
  "session": "0b1e6f2c-6a39-4d57-9a3e-5b7c1f0d2e44", "messages": ["m1", "m2"], "last_known": "m0"
}}
{"result": {"messages": ["m1"], "knows_all": true}}
```

#### files

Lists the files on disk belonging to `session` so meh can remove them when the thread is deleted. Put conversation logs in `records`
and any other per-session files in `leftovers`. For safety, meh rejects any path outside `keeps_in`, any file whose filename does
not contain `session`, and any `session` shorter than 16 characters.

```json
{"method": "files", "params": {"session": "0b1e6f2c-6a39-4d57-9a3e-5b7c1f0d2e44"}}
{"result": {"records": ["/home/dana/.meh/kept/acme/0b1e6f2c-6a39-4d57-9a3e-5b7c1f0d2e44.jsonl"], "leftovers": []}}
```

## Notifications the adapter sends

Notifications have no `id` and expect no reply. meh shows `writes`, `thinks`, `retries`, `background_said` and `workflow` while they're current,
and keeps none of them.

### Turn lifecycle

Send `turn_began` when a turn starts and `turn_ended` with `finished`, `stopped`, or `failed` when it ends. Include `used` on
`turn_ended` only if the agent computes the whole turn's token total itself; otherwise meh sums the `used` notifications from the
turn. `used` is turn-scoped and ignored outside an active turn.

`counted` on `turn_ended` is an optional authoritative cumulative session checkpoint for agents that track a running total across
turns. When present, meh saves it as the session baseline for future resumes; it does not replace `turn_ended.used` or compute
each turn's usage as a difference from that baseline. Omit `counted` when the agent only reports per-response usage.

```json
{"method": "turn_began"}
{"method": "turn_ended", "params": {"how": "finished"}}
{"method": "turn_ended", "params": {"how": "stopped"}}
{"method": "turn_ended", "params": {"how": "failed", "error": "Acme is overloaded", "used": {"input": 1200, "output": 300, "cache_read": 0, "cache_write": 0}, "counted": {"input": 4200, "output": 900, "cache_read": 1200, "cache_write": 100, "cost_micros": 12500}}}
```

Send `cut_off` if the agent's own program dies during a turn. meh marks any still-running steps as failed, stops listening to this
adapter, probes `what_it_heard`, and continues in a new session. If the adapter process itself exits, meh treats that the same
way. So if the program dies when no turn is running, exit the adapter. A `say` it had not answered by then counts as unsure.

```json
{"method": "cut_off", "params": {"error": "Acme stopped unexpectedly"}}
```

### Message delivery

Send `heard` once the agent has read a message (or an `answer`), and `dropped` if the agent will never read it. meh accepts at most
one of these per message ID, and ignores unknown IDs.

```json
{"method": "heard", "params": {"message": "m1", "saved": true}}
{"method": "dropped", "params": {"message": "m2"}}
```

Set `saved` to `true` only if the message is already written to the stored conversation. With `saved: false`, meh will still check
`what_it_heard` if the session crashes before the turn ends.

### Streaming and replies

`reply` is the adapter's ID linking streamed `writes` chunks to the final `wrote` message. `writes` carries only the newly arrived
text (`append`) and is displayed live; `wrote` is what meh saves, with `text`, blocks in `content`, or both (a `wrote` with neither
is rejected). Send `thinks` while the agent is reasoning before writing, or `thinking` with a short one-line `summary` when the
agent provides a reasoning summary.

```json
{"method": "thinks"}
{"method": "thinking", "params": {"summary": "Checking the cart reducer"}}
{"method": "writes", "params": {"reply": "r1", "append": "The cart "}}
{"method": "wrote", "params": {"reply": "r1", "text": "The cart is empty because…"}}
```

### Tool steps

`kind` is `read`, `edit`, `run`, `search`, or `other`. `status` is `running`, `done`, or `failed`. meh records the first `running`
notification (up to 1,000 open steps at once) and the final `done` or `failed` notification. If the turn ends while a step is still
`running`, meh marks that step as `failed`.

Set `tool` to the tool's name, using `server.tool` for MCP tools. meh filters out most of its own `meh.*` tools because they
render their own UI cards. `subject` is what people see, such as the file or the command, and `about` is the agent's own short
description of the step, if it has one. Set `helper` to identify work done by an agent's internal subagent.

```json
{"method": "step", "params": {"id": "s1", "kind": "edit", "subject": "src/cart.ts", "status": "running"}}
{"method": "step", "params": {
  "id": "s1", "kind": "edit", "subject": "src/cart.ts", "status": "done",
  "files": [{"path": "src/cart.ts", "added": 3, "removed": 1}],
  "result": [{"type": "text", "text": "Edited"}],
  "tool": "edit", "about": "Read the cart from storage", "helper": "h1"
}}
```

### Plan

Each `plan` notification replaces the previous plan list. Each item's `status` is `pending`, `doing`, or `done`.

```json
{"method": "plan", "params": {"items": [{"text": "Find the cause", "status": "doing"}]}}
```

### Usage

Send `used` after each model response (`began_ms` must be at most `ended_ms`). It is turn-scoped: meh ignores `used` outside an
active turn. It may carry cost-only charges (zero tokens with a positive `cost_micros`).

`input` excludes `cache_read` and `cache_write`; the cache buckets are additive, so the total is
`input + output + cache_read + cache_write`. `output` includes reasoning or thinking tokens, counted once. `cost_micros` is in
millionths of a US dollar—include it only when the agent knows the actual price. Set `cut_off: true` if the model response stopped
before finishing.

```json
{"method": "used", "params": {
  "model": "acme-1",
  "usage": {"input": 1200, "output": 300, "cache_read": 800, "cache_write": 0, "cost_micros": 5200},
  "began_ms": 1766500000000, "ended_ms": 1766500004000, "first_chunk_ms": 1766500000900,
  "helper": "h1", "cut_off": true
}}
```

`context_used` says how much of the model's context the latest single request occupied, without its helpers—not the cumulative
turn or session spend. Leave out `window` if you don't know how much fits: meh keeps the last one while the same named `model` is
reported, but never inherits a window for an unknown (`null`) model. A default measurement with `tokens: 0` and no `window` or
`model` resets the context figure for a new session.

```json
{"method": "context_used", "params": {"tokens": 212400, "window": 1000000, "model": "acme-1"}}
```

### Plan limits and pauses

Both `limits` and `paused` are ignored when the thread pays with a provider API key.

`limits` reports how much of a plan is used (up to 16 entries). `window` is a positive duration such as `5-hour`, `week`, or `month`
(in minutes, hours, days, weeks, or months). Use `limit` (with a human-readable `name`) for a cap on specific models; omitting
`limit` defaults to `"all"`.

`paused` tells meh during a turn that a plan limit was hit. It does not end the turn by itself, so send `turn_ended` with
`stopped` right after. With `auto_resume: true`, meh resumes the thread at `until_ms` (at most 31 days ahead). If the agent does
not know when the limit resets, pass a retry time in `until_ms` and set `tries_again: true`.

```json
{"method": "limits", "params": {"limits": [
  {"window": "5-hour", "used_percent": 29.5, "resets_at_ms": 1766510000000},
  {"limit": "acme-max", "name": "Acme Max", "window": "week", "used_percent": 80}
]}}
{"method": "paused", "params": {"window": "5-hour", "until_ms": 1766510000000, "auto_resume": true, "tries_again": false}}
```

### Retries, safety blocks, and sign-outs

`retries` displays a live notice while the agent retries and is not saved. `blocked` records a safety refusal during a turn along
with the fallback model that continued. `signed_out` tells meh the account stopped working so meh prompts the user to sign in again.

```json
{"method": "retries", "params": {"why": "Acme is overloaded"}}
{"method": "blocked", "params": {"category": "cyber", "model": "acme-1", "went_on_with": "acme-1-mini"}}
{"method": "signed_out"}
```

### Background tasks

meh accepts `background`, `background_said` and `workflow` only when `can.runs_in_the_background` is `true`.

`background` replaces the full list of running background tasks (up to 200); send an empty list when none remain. Set `is_left:
true` on a task that kept running after its turn ended and that the agent is not waiting for. `background_said` sends the tail of
a task's output; meh keeps at most the last 64 KiB.

```json
{"method": "background", "params": {"tasks": [{"id": "t1", "subject": "npm test", "since_ms": 1766500000000, "is_left": true, "helper": "h1"}]}}
{"method": "background_said", "params": {"task": "t1", "command": "npm test", "output": "12 passed\n", "last_output_ms": 1766500003000}}
```

`workflow` is for a background task that runs agents of its own, in one or more steps. Each one replaces the last for that `task`,
with every step and every agent so far: meh counts them and shows the ones that matter. Send it when something changes, at most
every 2 seconds, and every 6 seconds otherwise, for people who open the thread later. `status` is `waiting`, `running`, `done` or
`failed`. `activity` is what the agent does now, with the `kind` and `subject` of a step.

```json
{"method": "workflow", "params": {"task": "t2", "steps": [
  {"name": "Fix", "agents": [{"id": "a1", "name": "phones", "status": "done", "began_ms": 1766500000000, "ended_ms": 1766500060000}]},
  {"name": "Review", "agents": [{"id": "a2", "name": "phones", "status": "running", "began_ms": 1766500061000, "model": "Acme 1",
    "prompt": "Review the fix for phones", "activity": {"kind": "run", "subject": "npm test"}}]},
  {"name": "Land"}
]}}
```

### Scheduled wake-ups

`wake_ups` replaces the full list of times the agent plans to start a turn on its own (up to 200); send an empty list when none
remain. `plans_nothing` says with `is_so: true` that the agent surely has no wake-ups, and with `false` that this has changed. It
is for an agent that cannot tell right after it starts: meh remembers the answer and passes it back in `start`'s
`before.plans_nothing`.

```json
{"method": "wake_ups", "params": {"wake_ups": [{"id": "w1", "text": "Look at the build", "at_ms": 1766510000000}]}}
{"method": "plans_nothing", "params": {"is_so": true}}
```

### Questions

`asks` poses a question to the user during a turn (up to 200 choices). `pick` is the 0-based index of the choice the agent suggests.
When `blocks` is `true`—or omitted—the turn waits for meh to send `answer`.

```json
{"method": "asks", "params": {"question": "q1", "text": "Which screens?", "choices": ["Phones only", "All"], "pick": 0, "blocks": true}}
```

### Session state

`rests` tells meh whether the adapter is idle and can be shut down without losing work (`can: true`, which meh honors only when no
turn is running and no messages are unheard). Send it whenever that changes: `can: false` as long as the agent still has work of
its own between turns. Set `may_begin: true` if the agent keeps messages it was given in a queue of its own and would begin a turn
with one even after `stop`. When it still has an unread one, meh then ends the adapter instead of sending `stop`.

`named` sets the thread title (accepted only when `can.names_threads` is `true`). `compacted` records that the agent compacted its
conversation. `session` replaces the session ID, and `can` replaces the entire capability set returned by `start`.

```json
{"method": "rests", "params": {"can": true, "may_begin": false}}
{"method": "named", "params": {"title": "Fix the empty cart"}}
{"method": "compacted"}
{"method": "session", "params": {"session": "7d0c1a52-90be-4f0e-8a55-1c2f6de0b9a3"}}
{"method": "can", "params": {"steer": true}}
```

## Never losing or repeating a message

If an agent reads a message twice, it may repeat side effects; if it misses a message, the user is left waiting. meh tracks every
message in one of three states:

- **Heard:** the adapter sent `heard`. If `saved` is `true`, meh knows the message is durable on disk.
- **Not heard:** the adapter returned `true` from `give_back`, sent `dropped`, or refused the message. meh keeps the message and
  sends it again. If it was the message that begins a turn, the thread first waits for a person, unless they stopped the turn
  themselves or the code says otherwise (see [Refusing a request](#refusing-a-request)).
- **Unsure:** the adapter returned code `5`, timed out, or died before settling the message. meh starts a probe and calls
  `what_it_heard`. If the probe cannot confirm either way, meh resends the message with a note warning the agent that it may have
  read it already.

Never refuse a message with a normal error code if the agent might already have received it. Whenever there is any doubt, return
code `5`.

## Refusing a request

An error's `message` is shown to users, so write it in plain words. Five error codes have special meaning to meh:

- **`1`: Nobody is signed in,** or the account no longer works. meh asks the user to sign in again.
- **`2`: The session is gone.** Used for `start` and `what_it_heard`. meh starts a fresh session and summarizes what happened
  before.
- **`3`: Never.** The agent cannot accept this message as sent, for example because it is too large. meh retries with less context
  and gives up on the message if it is still refused.
- **`4`: Stopped.** The session stopped before taking the message. meh closes it and sends the message again in a new session.
- **`5`: Unsure.** The agent may already have taken the message. meh probes `what_it_heard` before deciding whether to resend.

Any other error code means the request was refused and the agent definitely did not take the message.

```json
{"error": {"code": 1, "message": "Acme signed you out"}}
```

## Testing an adapter

`crates/mehd/tests/all/adapted.rs` runs the minimal test agent, Pi and Codex through the same integration suite against a mock model
service: a full turn, resuming a session, steering, stopping, refusals, sandboxing, and killing the process at every stage without
losing a message. Register a new adapter and its binary there to run the same suite against it.
`crates/mehd/tests/all/adapted/signing_in.rs` covers sign-in, local device accounts, and limits, and `codex.rs` beside it runs the
real Codex on a pretend plan until it is used up.

```sh
mise test adapted
```
