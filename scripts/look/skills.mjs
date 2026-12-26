import { execFileSync, spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout } from 'node:timers/promises';

const FEW = {
  'pr-writer': 'Create or refresh reviewer-facing PR titles and descriptions. Use when opening a PR, updating its title or body, or preparing branch changes for review.',
  'ship-it': 'Checks, commits and pushes what you finished.',
  'write-tests': 'Writes tests the way we do, with one helper for each kind of wait. Use when a change has none, or a test only fails sometimes.',
};
const MANY = Object.fromEntries(Array.from({ length: 60 }, (_, at) => [`runbook-${at + 1}`, `What to do when service ${at + 1} is down.`]));
const ONE = {
  'ship-it': 'Checks, commits and pushes what you finished.',
};
const TOO_BIG = 33 * 1024 * 1024;
const SLOW_MS = 8_000;
const repositories = { 'acme/skills': FEW, 'acme/runbooks': MANY, 'acme/one': ONE, 'dana/dotfiles': null, 'acme/monorepo': null, 'acme/slow': FEW };
const WHO = 'T <t@example.com> 1700000000 +0000';
const STRIP = ['GIT_DIR', 'GIT_INDEX_FILE', 'GIT_PREFIX', 'GIT_WORK_TREE'];

let root;
let owned = false;
const built = new Map();

function cleanEnv(extra = {}) {
  const env = { ...process.env, ...extra };
  for (const name of STRIP) delete env[name];
  return env;
}

export function clean() {
  if (root && owned) rmSync(root, { recursive: true, force: true });
  root = undefined;
  owned = false;
  built.clear();
}

export function setRoot(folder) {
  clean();
  if (folder) {
    root = folder;
    owned = false;
  }
}

function storeRoot() {
  if (!root) {
    root = mkdtempSync(join(tmpdir(), 'meh-look-skills-'));
    owned = true;
    process.once('exit', clean);
  }
  return root;
}

function entry(path, content) {
  const bytes = Buffer.isBuffer(content) ? content : Buffer.from(content);
  return Buffer.concat([Buffer.from(`M 100644 inline ${path}\ndata ${bytes.length}\n`), bytes, Buffer.from('\n')]);
}

function commitStream(ref, mark, files) {
  return Buffer.concat([
    Buffer.from(`reset ${ref}\n\ncommit ${ref}\nmark :${mark}\ncommitter ${WHO}\ndata 0\n`),
    ...files.map(([path, content]) => entry(path, content)),
    Buffer.from('\n'),
  ]);
}

function skillFiles(skills, version) {
  const files = [['README.md', 'Hello.\n']];
  for (const [name, about] of Object.entries(skills ?? {})) {
    const changes = name === 'write-tests' ? 1 : version;
    files.push([`skills/${name}/SKILL.md`, `---\nname: ${name}\ndescription: ${about}\n---\nVersion ${changes}.\n`]);
  }
  return files;
}

function ensure(repository) {
  const cached = built.get(repository);
  if (cached) return cached;
  const folder = join(storeRoot(), `${repository}.git`);
  mkdirSync(folder, { recursive: true });
  const env = cleanEnv();
  const git = (args, input) => execFileSync('git', args, { cwd: folder, env, input, maxBuffer: 1 << 26 });
  git(['init', '-q', '--bare']);
  git(['config', 'uploadpack.allowFilter', 'true']);
  git(['config', 'uploadpack.allowAnySHA1InWant', 'true']);
  let stream;
  if (repository === 'acme/monorepo') {
    const files = [
      ['README.md', 'Hello.\n'],
      ['skills/big/SKILL.md', '---\nname: big\ndescription: Too big for a skill pack.\n---\n'],
      ['skills/big/data.bin', Buffer.alloc(TOO_BIG)],
    ];
    stream = Buffer.concat([commitStream('refs/heads/main', 1, files), Buffer.from('get-mark :1\n')]);
  } else if (repositories[repository] === null) {
    stream = Buffer.concat([commitStream('refs/heads/main', 1, [['README.md', 'Hello.\n']]), Buffer.from('get-mark :1\n')]);
  } else {
    const skills = repositories[repository];
    stream = Buffer.concat([
      commitStream('refs/heads/v1', 1, skillFiles(skills, 1)),
      commitStream('refs/heads/main', 2, skillFiles(skills, 2)),
      Buffer.from('get-mark :1\nget-mark :2\n'),
    ]);
  }
  const lines = git(['fast-import', '--quiet', '--force'], stream).toString('utf8').trim().split('\n');
  const pair = [lines[0], lines[1] ?? lines[0]];
  built.set(repository, pair);
  return pair;
}

export function isGit(pathname) {
  const [, repository] = /^\/([^/]+\/[^/]+)\.git\//.exec(pathname) ?? [];
  return repository in repositories;
}

export async function serveGit(request, response, url) {
  const [, repository] = /^\/([^/]+\/[^/]+)\.git\//.exec(url.pathname) ?? [];
  if (!(repository in repositories)) return response.writeHead(404).end();
  ensure(repository);
  const chunks = [];
  for await (const chunk of request) chunks.push(chunk);
  const body = Buffer.concat(chunks);
  const env = cleanEnv({
    GIT_PROJECT_ROOT: storeRoot(),
    GIT_HTTP_EXPORT_ALL: '1',
    REMOTE_USER: 'dana',
    REQUEST_METHOD: request.method,
    PATH_INFO: url.pathname,
    QUERY_STRING: url.search.slice(1),
    CONTENT_TYPE: request.headers['content-type'] ?? '',
    HTTP_CONTENT_ENCODING: request.headers['content-encoding'] ?? '',
    GIT_PROTOCOL: request.headers['git-protocol'] ?? '',
  });
  const said = await new Promise((resolve, reject) => {
    const child = spawn('git', ['http-backend'], { env, stdio: ['pipe', 'pipe', 'ignore'] });
    const out = [];
    child.stdout.on('data', (part) => out.push(part));
    child.on('error', reject);
    child.on('close', () => resolve(Buffer.concat(out)));
    child.stdin.on('error', () => {});
    child.stdin.end(body);
  });
  const end = said.indexOf('\r\n\r\n');
  if (end < 0) return response.writeHead(500).end();
  const headers = {};
  let status = 200;
  for (const line of said.subarray(0, end).toString('utf8').split('\r\n')) {
    const at = line.indexOf(': ');
    if (at < 0) continue;
    const name = line.slice(0, at);
    const value = line.slice(at + 2);
    if (name === 'Status') status = Number.parseInt(value.slice(0, 3), 10);
    else headers[name] = value;
  }
  response.writeHead(status, headers).end(said.subarray(end + 4));
}

export async function answer(path, isSignedIn) {
  const [, repository, rest = ''] = /^\/repos\/([^/]+\/[^/]+)(\/.*)?$/.exec(path) ?? [];
  if (!(repository in repositories)) return undefined;
  const id = Object.keys(repositories).indexOf(repository) + 1;
  if (!rest) return JSON.stringify({ id, full_name: repository, private: false, default_branch: 'main' });
  if (rest.startsWith('/commits/')) {
    if (repository === 'acme/slow') await setTimeout(SLOW_MS);
    const [v1, v2] = ensure(repository);
    return isSignedIn ? v2 : v1;
  }
  return undefined;
}
