import { createHash } from 'node:crypto';

export const EXTENSION = 'io.modelcontextprotocol/skills';
const CHANGES_AFTER_MS = 60_000;
const sum = (text) => createHash('sha256').update(text).digest('hex');
const sheet = (name, about, text) => `---\nname: ${name}\ndescription: ${about}\n---\n\n${text}\n`;

const triage = (hasChanged) => ({
  about: "Sort what's new by how much it hurts, and give each one an owner. Use when somebody asks what broke since yesterday, wants the list of new tickets put in order, isn't sure who should look at one, or has just come on call and needs to know where to start. Not for closing tickets or for writing up what happened.",
  files: {
    'SKILL.md': `# Sort what's new

1. List what came in since yesterday.
2. Run \`scripts/${hasChanged ? 'collect.sh --all' : 'collect.sh'}\` to gather what's around each one.
3. Say what hurts most, and who it's for. [Who owns what](reference/owners.md) has the names.

Ask before you close anything.`,
    'scripts/collect.sh': `#!/bin/sh\necho "collected ${hasChanged ? 'everything' : 'today'}"\n`,
    'reference/questions.md': `# What to ask\n\n${Array.from({ length: 40 }, (_, at) => `## Question ${at + 1}\n\nWho can't do what they came for, since when, and what did they see instead?`).join('\n\n')}\n`,
    'reference/owners.md': '# Who owns what\n\n- api: dana\n- web: sam\n',
    ...(hasChanged && { 'reference/levels.md': '# How much it hurts\n\n1. Nobody can pay\n' }),
  },
});
const all = (hasChanged) => ({
  triage: triage(hasChanged),
  handover: { about: 'Write what the next one on call has to know. Use at the end of a week.', files: { 'SKILL.md': '# Hand it over\n\nSay what broke, what still does, and what to watch.' } },
  runbook: { about: 'What to do when payments stop. Use when somebody says they were charged twice or not at all.', files: { 'SKILL.md': '# When payments stop\n\n1. Look at the queue first.\n2. Say so in the channel.' }, isUnlisted: true },
  'live-status': { about: "What's up right now.", files: { 'SKILL.md': '# Right now' }, isDynamic: true },
});

export function keepsSkills(since) {
  const kept = () => Object.entries(all(Date.now() - since() > CHANGES_AFTER_MS)).map(([name, { about, files, isDynamic, isUnlisted }]) => {
    const texts = Object.fromEntries(Object.entries(files).map(([path, text]) => [`skill://${name}/${path}`, path === 'SKILL.md' ? sheet(name, about, text) : text]));
    const resources = Object.entries(texts).map(([uri, text]) => ({ uri, digest: `sha256:${sum(text)}`, size: Buffer.byteLength(text) }));
    return { texts, isUnlisted, entry: { uri: `skill://${name}/SKILL.md`, frontmatter: { name, description: about }, resources: isDynamic ? 'dynamic' : resources } };
  });
  return {
    'skills/list': () => ({ skills: kept().filter((it) => !it.isUnlisted).map((it) => it.entry) }),
    'skills/get': ({ uri }) => ({ skill: kept().find((it) => it.entry.uri === uri)?.entry }),
    'resources/read': ({ uri }) => {
      const text = kept().map((it) => it.texts[uri]).find((it) => it !== undefined);
      return text === undefined ? undefined : { contents: [{ uri, mimeType: 'text/plain', text }] };
    },
  };
}
