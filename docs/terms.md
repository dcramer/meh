# Staying within the makers' terms

Read this before you change `extensions/*/native`, `mehd/src/harness`, `mehd/src/adapter`, `mehd/src/install` or `agents/claude.mjs`. It's our
reading, not legal advice, of 17 December 2026.

## Our rules

| Rule | What makes sure |
| --- | --- |
| **The program is the maker's own.** meh gets it from them, checks it, and never writes to it | `mehd/src/install` |
| **Its prompt and its tools are its own.** meh adds nothing to the prompt. It adds an MCP server, the [skills people picked](#skills), hooks that tell only meh something, and a folder at the start of its `PATH` with the commands that extensions bring | The lists below |
| **Only supported ways in:** the Agent SDK, `codex app-server`, `agy acp`, `agy usage`, `pi --mode rpc`, `grok agent --no-leader stdio` and `copilot --acp --stdio`, with options on a list | The lists below, `ACP_RULES` in `meh-acp`, and `session.mjs` in Pi's extension |
| **Signing in is the maker's own flow.** meh never reads Claude's or Google's tokens | `Agents::sign_in` |
| **One person's account does that person's work.** No sharing, and no switching accounts to get past a limit | A thread's profile can't change |
| **The agent says it's run by meh** | `initialize` in each session |

What isn't on a list is refused before the agent sees it: `RULES` and `SETTINGS` in `codex/native/src/param_allowlist.rs`, `RULES` in
`antigravity/native/src/param_allowlist.rs`, and `MAY_SET` in `agents/claude.mjs`. **Before you add to one,** find the option in the
maker's documentation and check it against the terms below. Never `developerInstructions`, `baseInstructions`,
`dynamicTools` or session/request `_meta`: they change the prompt or the tools. Documented per-tool MCP `_meta`
on meh's own tools is allowed: Anthropic's `anthropic/alwaysLoad`, and Google's `antigravity/alwaysLoad`, which is in the release notes
of 1.3.3.

**Four of Claude Code's tools are off,** with the SDK's documented `disallowedTools`. `EnterWorktree`, because meh makes the
worktrees. `AskUserQuestion`, `EnterPlanMode` and `ExitPlanMode`, because they hold a turn open until a person answers, and
the SDK only offers them to a program that approves each tool. `user_ask` asks for every agent instead, and shows once the
turn ends. Turn off no others.

T3 Code signs people in as meh does, but also adds to Claude Code's prompt and reads Claude's token. Don't copy that.

## The cache

A maker keeps the start of each request ready: the tools, then the prompt, then the conversation. A change to one throws
away all after it, which is slower and uses up a plan faster. So a thread starts with exactly what the program sends
without meh, but for [skills](#skills) and meh's own eager MCP tools, and that never changes on the way. Only a person's choice starts it over: another
model, or a yes to a program they're trying or to an extension with tools for the project.

**Every agent has to look tools up when it needs them,** by itself, since one connector can have 80. An agent that can't
isn't added. The exceptions, which get every definition, are GPT-5.5 on a ChatGPT plan and Codex with a provider's key. meh's
own tools are always in view in Codex, with `omit_tools_from`. On a plan, `supports_search_tool` is off for models that would
send OpenAI a `tool_search`, which fails there.

What meh says of itself is in its MCP server's `instructions`. Codex counts on the first 512 characters, and Antigravity puts
them in a file, so what matters most is in the tools' descriptions too.

What connectors say of themselves goes together in the `instructions` of `meh_connectors`, with their names first. Codex lists only
its first line, up to 250 characters, so the first sentence of each is there too if it fits. It gives the rest with each tool it
looks up. Claude Code cuts it at 4,096. Antigravity shows none of it, so there `meh_connectors` has a tool `instructions` that's
always in view if one has something to say. Its description has the first sentence of each, 1,024 bytes in all, and a call gives the
rest. meh never marks a connector's own tools.

## Skills

Each agent gets a stand-in for each, the way its maker documents: Claude Code as a plugin with nothing but skills, Codex with
`skills/extraRoots/set`, Antigravity in ACP's `additionalDirectories`, and Pi with `--skill`. It has the skill's name and what it's for, and says to get the
rest with `skill_load`, from the MCP server `meh`. That puts the whole skill with the thread's files, since scripts need a
folder.

A project's own are in `.agents/skills`. Claude Code only reads `.claude/skills`, so `additionalDirectories` gives it a folder with
links to those it lacks. The runner makes it where the agent runs, so a sandbox only sees its own. The model is told the folder's
path, so that never changes for a worktree.

**Never put the skill itself where an agent looks for skills,** also not once somebody said yes to it. MCP's skills extension forbids
that for a connector's. The agent would run what's in it as it loads, and nothing would check it anymore.

The gateway keeps a copy of each version that's on. **We differ from MCP's skills extension in two ways, on
purpose:**

- It says to get a skill's files only when they're read. We get all of them once somebody switches it on, so that a broken one shows
  then, and agents have it while its server is down. We never get those of a skill that's off, but for what a person opens.
- It says that a change takes the yes back. With us the version somebody said yes to stays on, and the new one waits,
  unless a person lets that source's new versions go live by themselves.

Codex only lists their names unless `features.omit_skill_descriptions` is off, so meh turns it off.
It also turns off `features.goals`: a goal is meh's own, the same for every agent, and Codex would start turns by itself.

[A person's own stay out](architecture.md#what-a-thread-reads), also with what the makers have for it: `CLAUDE_CONFIG_DIR`,
`settingSources` and `claudeMdExcludes` in Claude Code, `CODEX_HOME`, `skills.config`, `hooks.state`, `notify`, `features.plugins`, `allow_login_shell` and
`features.shell_snapshot` in Codex, `--gemini-dir` in Antigravity, `GROK_HOME` with `GROK_CLAUDE_*_ENABLED` and `GROK_CURSOR_*_ENABLED` off in Grok Build, and `COPILOT_HOME` with `--disable-builtin-mcps` in GitHub Copilot.

## What says that an agent heard something

After a crash, meh asks the agent's own session what it heard before it says anything again. Claude Code and Codex are queried
through their own APIs without reading session files directly; Pi's adapter reads Pi's session file.

| | A message's ID | How its session is asked |
| --- | --- | --- |
| **Claude Code** | `uuid` | `getSessionMessages()` and `getSessionInfo()` |
| **Codex** | `clientUserMessageId`. "OK" to `turn/steer` doesn't say it was read | `thread/turns/list`, in a new `app-server` |
| **Antigravity** | None | It can't be, so it hears the message again, with a warning |
| **Pi** | Message entry | Reads Pi's session file in `extensions/pi/probe.mjs` |

Claude Code and Codex name a message a moment before they save it, so the last one named is asked about too.

## Testing it

The tests in `mehd/tests/all/harness` run the real programs with a pretend model and no account, and read what they send.
`mise test` runs them on Linux when an adapter changes. By hand:

```bash
mise x -- scripts/agents-for-tests.sh
mise x -- cargo nextest run --locked --workspace --run-ignored only -E 'package(mehd) & binary(all) & test(/^harness::/) - test(/real::/)'
```

Nothing runs the real Antigravity: `tests/data/antigravity.mjs` stands in for it. `harness::real::` uses the user's accounts
and costs money. Don't add more of those.

## What the terms say

| | Allows | Doesn't allow |
| --- | --- | --- |
| **Anthropic:** [legal](https://code.claude.com/docs/en/legal-and-compliance), [consumer terms](https://www.anthropic.com/legal/consumer-terms) | Running the unmodified Claude Code, with a person's own subscription, key or cloud | Changing it. Restricting a way to sign in. Storing or passing on Claude.ai sign-ins. Offering Claude.ai login of your own, or sending requests through a plan |
| **OpenAI:** [Sign in with ChatGPT](https://openai.com/policies/sign-in-with-chatgpt-terms/). Codex is Apache 2.0 | A ChatGPT plan from an open-source app, on devices that only the user controls | Splitting usage or rotating accounts. Using the plan for another app. Background use without consent |
| **Google:** [Antigravity](https://antigravity.google/terms) | Running the unmodified `agy` through ACP, with MCP servers, skills, hooks and plugins | Using its sign-in outside `agy`, or it as a plain model for another agent |
| **xAI:** [Terms of Service](https://x.ai/legal/terms-of-service) | Running the unmodified `grok` CLI through ACP with a person's own Grok account | Altering the CLI or sharing accounts |
| **GitHub:** [GitHub Copilot terms](https://docs.github.com/en/site-policy/github-terms/github-terms-for-additional-products-and-features#github-copilot) | Running the unmodified `copilot` CLI through ACP with a person's own Copilot plan | Altering the CLI or sharing accounts |

Within one Claude profile, the other ways to pay are blanked, so only the account you picked pays. ChatGPT's tokens stay on
the gateway, and workers get a short one, in memory.

## Open

Only the makers, or the person who publishes meh, can settle these. Most important first.

1. **Logos.** Anthropic wants approval first and no change of colour, and Google its own artwork. The app shows all three in
   one colour. Plain names need no permission.
2. **Anthropic's Commercial Terms,** for whoever runs Claude Code in a product.
3. **Codex's hook.** meh says its own is fine with `hooks.state`, which isn't documented. The documented
   `--dangerously-bypass-hook-trust` would let all hooks run. `features.plugins` and
   `features.omit_skill_descriptions` are only in Codex's published schema.
4. **A Gemini API key.** Its terms forbid bypassing requests for confirmation, and meh runs `agy` with
   `--dangerously-skip-permissions`.
5. **Names of threads on a ChatGPT plan** use a little of it, and meh doesn't say so.
6. **Antigravity's `--gemini-dir` and `AGY_CLI_DISABLE_AUTO_UPDATE`** aren't documented.
7. **Claude subscriptions, in writing.** The maintainer was told that signing in this way is fine. The
   [Agent SDK's page](https://code.claude.com/docs/en/agent-sdk/overview) still asks products for approval.
