import { execFileSync } from 'node:child_process';

const IN_A_NIGHTLY = /^(agents|crates|extensions|ios|web\/conversation)\/|^scripts\/(install|package)\.sh$/;
const ONLY_FOR_US = /(^|\/)(tests?|dev|UITests)\/|[._-]tests?\.|\/tests\.rs$|^crates\/(meh-testing|meh-mac-room)\/|\.md$/;
const PHONE_APP = /^(ios|crates\/meh-phone)\//;
const CONVERSATION = /^web\/conversation\//;
const TAKES_BACK = /\b(?:reverts commit|takes back) ([0-9a-f]{7,40})\b/i;
const KINDS = ['feat', 'fix', 'perf', 'revert'];
const NOT_WEIGHED = /\.(json|snap|svg)$/;

export function commits(since, cwd) {
  if (!/^v\d+\.\d+\.\d+(-dev\.\d+)?$/.test(since)) throw new Error('nothing says which version people have');
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, stdio: ['ignore', 'pipe', 'inherit'] });
  const from = git('rev-parse', '--verify', `refs/tags/${since}^{commit}`).trim();
  git('merge-base', '--is-ancestor', from, 'HEAD');
  const log = git('-c', 'core.quotepath=off', 'log', '--no-merges', '--reverse', '--numstat', '--no-renames', '--format=%x00%H%x00%s%x00%b%x00', `${from}..HEAD`, '--');
  const [, ...fields] = log.split('\0');
  const all = Array.from({ length: fields.length / 4 }, (_, at) => {
    const [hash, subject, body, numbers] = fields.slice(at * 4, at * 4 + 4);
    const taken = subject.match(/^Revert "(.+)"$/)?.[1];
    const [, first, scope = '', breaks, title = taken] = (taken ?? subject).match(/^(\w+)(?:\(([^)]*)\))?(!?): (.+)$/) ?? [];
    const kind = taken ? 'revert' : first;
    const changed = numbers.trim().split('\n').filter(Boolean).map((line) => line.split('\t')).filter(([, , file]) => IN_A_NIGHTLY.test(file) && !ONLY_FOR_US.test(file));
    const lines = changed.filter(([, , file]) => !NOT_WEIGHED.test(file)).reduce((sum, [added, removed]) => sum + (Number(added) || 0) + (Number(removed) || 0), 0);
    const text = body.replace(/^[A-Z][A-Za-z-]+-By: .*$/gim, '').trim();
    return { hash, subject, kind, scope, breaks: Boolean(breaks), title, text, lines, isInIt: changed.length > 0, isOnPhones: changed.some(([, , file]) => PHONE_APP.test(file) || (scope !== 'app' && CONVERSATION.test(file))) };
  });
  const undone = new Set();
  for (const one of all.filter((it) => it.kind === 'revert')) {
    const named = one.text.match(TAKES_BACK)?.[1];
    const other = all.find((it) => it !== one && (named ? it.hash.startsWith(named) : it.title === one.title));
    if (other) undone.add(other).add(one);
  }
  return { from, found: all.filter((one) => KINDS.includes(one.kind) && one.isInIt && !undone.has(one)) };
}
