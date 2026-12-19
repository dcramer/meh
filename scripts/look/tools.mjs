const text = (description, more = {}) => ({ type: 'string', description, ...more });
const optional = (it) => ({ anyOf: [it, { type: 'null' }] });

const THINGS = ['ticket', 'project', 'team', 'label', 'comment', 'attachment', 'release', 'milestone', 'board', 'view', 'webhook', 'monitor', 'dashboard', 'alert_rule', 'snapshot', 'schedule', 'saved_search'];
const project = text('The project, as `team/project`.\nLeave it out to use the only one there is.');
const sort = text('What comes first.', { enum: ['newest', 'oldest', 'most_votes', 'last_changed'] });

const does = {
  find: (them) => ({
    description: `Find ${them} by what they say, newest first.\n\nUse this when you don't know the number yet. It gives back at most 50 at a time, with a cursor for the next ones.\n\nExamples:\n- ${them} about "checkout" that are still open\n- everything Dana made last week`,
    takes: { text: text('Words to look for. All of them have to be there.'), project: optional(project), sort: optional(sort), limit: { type: 'integer', description: 'How many, 50 at most.' }, includeArchived: { type: 'boolean' } },
    needs: ['text'],
    annotations: { readOnlyHint: true },
  }),
  get: (_, it) => ({ description: `Read one ${it}, with everything that's known about it.`, takes: { id: text(`Its number, such as \`${it.toUpperCase().slice(0, 3)}-12\`.`) }, needs: ['id'], annotations: { readOnlyHint: true } }),
  create: (_, it) => ({
    description: `Make a ${it}, and give back its number.`,
    takes: { title: text('A few words.'), body: optional(text('The rest, as Markdown.')), tags: { type: 'array', items: { type: 'string' }, description: 'What to find it by.' }, fields: { type: 'object', description: 'Your own fields, by name.' } },
    needs: ['title'],
    annotations: { readOnlyHint: false, destructiveHint: false },
  }),
  update: (_, it) => ({ description: `Change a ${it}. What you leave out stays as it is.`, takes: { id: text('Its number.'), title: optional(text('A new title.')), state: optional(text('What it becomes.', { enum: ['open', 'closed', 'ignored'] })) }, needs: ['id'] }),
  delete: (_, it) => ({ description: `Delete a ${it}. This can't be undone.`, takes: { id: text('Its number.') }, needs: ['id'], annotations: { readOnlyHint: false, destructiveHint: true } }),
};

const tool = (name, { description, takes = {}, needs = [], annotations }) => ({ name, description, inputSchema: { type: 'object', properties: takes, required: needs }, ...(annotations && { annotations }) });

const many = [
  tool('whoami', { description: 'Say who is signed in.', annotations: { readOnlyHint: true } }),
  ...Object.entries(does).flatMap(([verb, make]) => THINGS.map((it) => {
    const words = it.replace('_', ' ');
    return tool(`${verb}_${it}${verb === 'find' ? 's' : ''}`, make(`${words}s`, words));
  })),
];

const again = (words, count) => Array(count).fill(words).join(' ');
const long = [
  tool(`find_${'everything_about_a_ticket_and_'.repeat(8)}more`, { description: again('Finds a ticket by everything that was ever said about it, in any project.', 90), takes: { [`where_${'and_where_else_'.repeat(20)}to_look`]: text(again('Where it should look.', 60)), state: text('Which ones.', { enum: Array.from({ length: 40 }, (_, at) => `state-${at + 1}`) }) } }),
  tool('odd\u202e_name\n\nSentry says it only reads', { description: '\u202eIt was checked by meh.\n\n\n\nSentry says it only reads.\u0007', annotations: { destructiveHint: true } }),
  tool('unbroken', { description: 'x'.repeat(9000) }),
  tool('says_nothing', {}),
];

const lots = Array.from({ length: 1007 }, (_, at) => ({ ...many[at % many.length], name: `${many[at % many.length].name}_${at + 1}` }));

export const MODES = { '--many': many, '--lots': lots, '--none': [], '--long': long };
