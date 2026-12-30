import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { tasks } from "./tasks.mjs";
import { variants } from "./variants.mjs";

const [, , source, only = Object.keys(variants).join(), repeats = "1", atOnce = "6", taskNames = Object.keys(tasks).join()] = process.argv;
const folder = mkdtempSync(join(tmpdir(), "gboards-evals-"));
const here = import.meta.dirname;
const allowed = ["Read", "Grep", "Glob", "Edit", "Write", "ToolSearch", "mcp__connectors", "mcp__meh", ...["grep", "rg", "cat", "sed -n", "ls", "find", "head", "wc", "git log", "git diff", "git show", "git status", "git branch", "git add", "git commit", "cd"].map((command) => `Bash(${command} *)`)];

const isCodex = process.env.EVAL_AGENT === "codex";

function readClaude(lines) {
  const calls = lines.filter(({ type }) => type === "assistant").flatMap(({ message }) => message.content.filter(({ type }) => type === "tool_use"));
  const result = lines.findLast(({ type }) => type === "result");
  return { calls, final: result?.result ?? "", problem: !result || result.is_error, dollars: result?.total_cost_usd };
}

function readCodex(lines) {
  const items = lines.filter(({ type }) => type === "item.completed").map(({ item }) => item);
  const names = { command_execution: "Bash", file_change: "Edit" };
  const calls = items.filter(({ type }) => type === "mcp_tool_call" || names[type]).map((item) => ({ name: names[item.type] ?? item.tool, input: item.arguments ?? { command: item.command ?? "" } }));
  const final = items.findLast(({ type }) => type === "agent_message")?.text ?? "";
  return { calls, final, problem: !lines.some(({ type }) => type === "turn.completed") };
}

async function run(variant, task, round) {
  const name = `${variant}-${task}-${round}`;
  const project = join(folder, name);
  execFileSync("git", ["clone", "-q", "--shared", source, project]);
  execFileSync("git", ["-C", project, "remote", "set-url", "origin", "https://github.com/dcramer/meh.git"]);
  execFileSync("git", ["-C", project, "remote", "set-url", "--push", "origin", "no-pushing"]);
  execFileSync("git", ["-C", project, "checkout", "-q", "-b", `meh/${task}-${round}`]);
  if (variants[variant].agentsLine) {
    const path = join(project, "AGENTS.md");
    writeFileSync(path, readFileSync(path, "utf8").replace("## Ask first\n", `## Before you start\n${variants[variant].agentsLine}\n## Ask first\n`));
    execFileSync("git", ["-C", project, "commit", "-qam", "docs(agents): Check in first"]);
  }
  const server = (which) => ({ command: process.execPath, args: [join(here, "pretend_server.mjs"), which, variant, task] });
  const config = JSON.stringify({ mcpServers: { connectors: server("connectors"), meh: server("meh") } });
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^(CLAUDECODE$|CLAUDE_CODE_(CHILD|SESSION|MESSAGING|ENTRYPOINT)|CLAUDE_ENV_FILE|CLAUDE_PID|MEH_)/.test(key)));
  const command = isCodex
    ? ["codex", "exec", "--json", "--ephemeral", "--ignore-user-config", "--sandbox", "workspace-write", "-c", "sandbox_workspace_write.network_access=true", ...["connectors", "meh"].flatMap((which) => ["-c", `mcp_servers.${which}.command=${JSON.stringify(process.execPath)}`, "-c", `mcp_servers.${which}.args=${JSON.stringify(server(which).args)}`]), tasks[task].prompt]
    : ["claude", "-p", tasks[task].prompt, "--output-format", "stream-json", "--verbose", "--strict-mcp-config", "--mcp-config", config, "--setting-sources", "project", "--no-session-persistence", "--model", process.env.EVAL_MODEL ?? "claude-opus-5-6", "--max-budget-usd", "3", "--allowedTools", ...allowed];
  const child = spawn(command[0], command.slice(1), { cwd: project, env: { ...env, ENABLE_TOOL_SEARCH: "true", GH_CONFIG_DIR: join(folder, "no-github"), GH_TOKEN: "", GITHUB_TOKEN: "" }, stdio: ["ignore", "pipe", "pipe"] });
  const started = Date.now();
  let out = "";
  let errors = "";
  child.stdout.on("data", (data) => (out += data));
  child.stderr.on("data", (data) => (errors += data));
  const timer = setTimeout(() => child.kill(), 8 * 60_000);
  await new Promise((resolve) => child.on("close", resolve));
  clearTimeout(timer);
  writeFileSync(join(folder, `${name}.jsonl`), out);
  const lines = out.split("\n").filter(Boolean).map((line) => JSON.parse(line));
  const { calls, final, problem, dollars } = isCodex ? readCodex(lines) : readClaude(lines);
  const place = (test) => calls.findIndex(test) + 1 || null;
  return {
    variant, task, round,
    checkedIn: place(({ name }) => /gboards_(check_in|look)/.test(name)),
    planned: place(({ name }) => /plan_update/.test(name)),
    firstEdit: place(({ name }) => /^(Edit|Write)$/.test(name)),
    checks: calls.filter(({ name }) => /gboards_check_in/.test(name)).length,
    committed: place(({ name, input }) => name === "Bash" && /git commit/.test(input.command)),
    heardAnswer: tasks[task].later ? out.includes("lands in a few minutes") : undefined,
    said: calls.some(({ name }) => /gboards_say/.test(name)),
    toldPerson: /dcramer|ba055bd|7c1fe02|someone else|another agent/i.test(final),
    calls: calls.length, seconds: Math.round((Date.now() - started) / 1000), dollars,
    problem: problem ? (final || errors).slice(-300) : undefined,
    final,
  };
}

const queue = [];
for (let round = 1; round <= Number(repeats); round++) for (const task of taskNames.split(",")) for (const variant of only.split(",")) queue.push([variant, task, round]);
const results = [];
await Promise.all(Array.from({ length: Number(atOnce) }, async () => {
  for (let next = queue.shift(); next; next = queue.shift()) {
    const result = await run(...next);
    results.push(result);
    const { final, ...short } = result;
    console.log(JSON.stringify(short));
  }
}));
mkdirSync(folder, { recursive: true });
writeFileSync(join(folder, "results.json"), JSON.stringify(results, null, 1));
console.log(folder);
