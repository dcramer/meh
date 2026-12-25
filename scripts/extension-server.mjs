import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:net';
import { createInterface } from 'node:readline';

export async function startExtension(command, { env, cwd, said }) {
  const listening = createServer();
  await new Promise((done) => listening.listen(env.MEH_SCREEN, done));
  const connected = once(listening, 'connection');
  const running = spawn(process.execPath, command, { env, cwd, stdio: ['pipe', 'pipe', 'inherit'] });
  const answers = new Map();
  createInterface({ input: running.stdout }).on('line', (line) => {
    const { id, result, error } = JSON.parse(line);
    answers.get(id)(result ?? error);
  });
  const [screen] = await connected;
  listening.close();
  createInterface({ input: screen }).on('line', (line) => said.push(JSON.parse(line)));

  const ask = (method, params) => {
    const id = answers.size + 1;
    const answered = new Promise((done) => answers.set(id, done));
    running.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    return answered;
  };
  const call = async (name, about = {}) => {
    const { content, isError = false } = await ask('tools/call', { name, arguments: about });
    return { text: content[0].text, content: content[0], isError };
  };
  const works = async (name, about) => {
    const { text, isError } = await call(name, about);
    assert.equal(isError, false, text);
    return text;
  };
  const end = async () => {
    if (running.exitCode !== null) return;
    const isOver = once(running, 'exit');
    running.stdin.end();
    await isOver;
  };
  return { running, screen, ask, call, works, end };
}
