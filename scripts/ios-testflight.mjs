import { execFileSync } from 'node:child_process';
import { setTimeout as after } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';
import { ownStore } from './app-store.mjs';

const GROUP = 'Beta';
const LONGEST_NOTES = 4000;
const NO_NOTES = {
  nightly: "Straight from main. It's newer than a release, and it may break.",
  stable: 'A new version of meh. What it brings is on GitHub.',
};
const LOOK_EVERY = 30_000;
const PROCESSED_WITHIN = 60 * 60_000;
const ON_ITS_WAY = ['PROCESSING', 'COMPLETE'];
const WAITS = ['READY_FOR_BETA_TESTING', 'BETA_APPROVED'];
const BEHIND = 'BEHIND_ANOTHER_REVIEW';
const SAYS = {
  IN_BETA_TESTING: 'Everybody in the group can install it',
  WAITING_FOR_BETA_REVIEW: 'Apple reviews it first. Then everybody in the group gets it',
  IN_BETA_REVIEW: 'Apple is reviewing it. Then everybody in the group gets it',
  [BEHIND]: "Apple is still reviewing an earlier build, so outside testers don't get this one. The next one asks again, or run this again for the same commit",
};

export function forTestFlight(markdown) {
  const text = markdown
    .replace(/^#+ /gm, '')
    .replace(/\*\*/g, '')
    .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '$1 ($2)')
    .replaceAll('`', '')
    .trim();
  if (text.length <= LONGEST_NOTES) return text;
  const rest = '\n\nThe rest is on GitHub.';
  const room = LONGEST_NOTES - rest.length;
  const end = text.lastIndexOf('\n', room);
  return `${text.slice(0, end > 0 ? end : room).trimEnd()}${rest}`;
}

export async function find(store, app, { version, build }) {
  const asked = new URLSearchParams({ 'filter[app]': app, 'filter[version]': build, 'filter[preReleaseVersion.version]': version, 'filter[preReleaseVersion.platform]': 'IOS', include: 'buildBetaDetail,betaGroups' });
  const { data, included = [] } = await store.ask('GET', `/v1/builds?${asked}`);
  if (!data?.length) return null;
  const detail = included.find((one) => one.type === 'buildBetaDetails');
  const groups = included.filter((one) => one.type === 'betaGroups').map((one) => one.id);
  return { id: data[0].id, processing: data[0].attributes.processingState, detail: detail?.id, inside: detail?.attributes.internalBuildState, outside: detail?.attributes.externalBuildState, groups };
}

export async function uploadStatus(store, about) {
  const app = await store.app();
  if (await find(store, app, about)) return 'yes';
  const asked = new URLSearchParams({ 'filter[platform]': 'IOS', 'filter[state]': ON_ITS_WAY.join(','), sort: '-cfBundleVersion', limit: '1' });
  if (about.to === 'team') {
    asked.set('filter[cfBundleShortVersionString]', about.version);
    asked.set('filter[cfBundleVersion]', about.build);
  }
  const { data = [] } = await store.ask('GET', `/v1/apps/${app}/buildUploads?${asked}`);
  const latest = data[0]?.attributes;
  if (!latest) return 'no';
  if (latest.cfBundleVersion === about.build && latest.cfBundleShortVersionString === about.version) return 'yes';
  if (latest.cfBundleVersion.localeCompare(about.build, 'en', { numeric: true }) > 0) return 'newer';
  return 'no';
}

export async function offer(store, { version, build, to, notes = '', channel, rest = after, now = Date.now }) {
  const app = await store.app();
  const group = to === 'team' ? await store.team(app) : await store.group(app, GROUP);
  const state = to === 'team' ? 'inside' : 'outside';
  const until = now() + PROCESSED_WITHIN;
  const processed = async (...still) => {
    for (;;) {
      const its = await find(store, app, { version, build });
      if (its && its.processing !== 'PROCESSING' && (its.processing !== 'VALID' || (its[state] && !['PROCESSING', ...still].includes(its[state])))) return its;
      if (now() > until) throw new Error(`Apple didn't have build ${build} ready within an hour. Run this again later: it won't be uploaded twice`);
      await rest(LOOK_EVERY);
    }
  };
  const its = await processed();
  if (its.processing !== 'VALID') throw new Error(`Apple couldn't use build ${build}: ${its.processing}. It sent an email that says why`);

  const said = await store.ask('GET', `/v1/builds/${its.id}/betaBuildLocalizations`);
  const english = said.data?.find((one) => one.attributes.locale === 'en-US');
  const say = (whatsNew) => {
    if (english) return store.ask('PATCH', `/v1/betaBuildLocalizations/${english.id}`, { data: { type: 'betaBuildLocalizations', id: english.id, attributes: { whatsNew } } });
    return store.ask('POST', '/v1/betaBuildLocalizations', { data: { type: 'betaBuildLocalizations', attributes: { whatsNew, locale: 'en-US' }, relationships: { build: { data: { type: 'builds', id: its.id } } } } });
  };
  const has = english?.attributes.whatsNew;
  for (const whatsNew of [forTestFlight(notes), has, NO_NOTES[channel]].filter(Boolean)) {
    if (whatsNew === has) break;
    try {
      await say(whatsNew);
      break;
    } catch (error) {
      if (![400, 409, 422].includes(error.status)) throw error;
      console.log(`Apple didn't take the notes: ${error.message}`);
    }
  }
  if (to === 'team') {
    const { inside } = await processed('READY_FOR_BETA_TESTING');
    if (inside !== 'IN_BETA_TESTING') throw new Error(`TestFlight doesn't give build ${build} to the team: ${inside}`);
    return `Everybody in ${group} can install it`;
  }
  await store.ask('PATCH', `/v1/buildBetaDetails/${its.detail}`, { data: { type: 'buildBetaDetails', id: its.detail, attributes: { autoNotifyEnabled: true } } });
  if (!its.groups.includes(group)) await store.ask('POST', `/v1/betaGroups/${group}/relationships/builds`, { data: [{ type: 'builds', id: its.id }] });

  const toBuild = { build: { data: { type: 'builds', id: its.id } } };
  const { outside } = await processed();
  if (WAITS.includes(outside)) {
    await store.ask('POST', '/v1/buildBetaNotifications', { data: { type: 'buildBetaNotifications', relationships: toBuild } }).catch((error) => {
      if (error.status !== 409) throw error;
    });
    return SAYS.IN_BETA_TESTING;
  }
  if (outside === 'READY_FOR_BETA_SUBMISSION') {
    try {
      await store.ask('POST', '/v1/betaAppReviewSubmissions', { data: { type: 'betaAppReviewSubmissions', relationships: toBuild } });
      return SAYS.WAITING_FOR_BETA_REVIEW;
    } catch (error) {
      if (!error.codes?.some((code) => code?.includes('ANOTHER_BUILD_IN_REVIEW'))) throw error;
      if (channel === 'stable') throw new Error(SAYS[BEHIND]);
      return SAYS[BEHIND];
    }
  }
  if (!SAYS[outside]) throw new Error(`TestFlight doesn't give build ${build} to anybody outside: ${outside}`);
  return SAYS[outside];
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const [step, version, build, to] = process.argv.slice(2);
    if (!['team', 'beta'].includes(to)) throw new Error("say who it's for: team or beta");
    const store = ownStore();
    if (step === 'has') {
      if (to === 'team') await store.team(await store.app());
      console.log(await uploadStatus(store, { version, build, to }));
    } else if (step === 'offer') {
      const channel = process.env.MEH_BUILT_FOR;
      const notes = channel === 'stable'
        ? execFileSync('gh', ['release', 'view', `v${version}`, '--json', 'body', '--jq', '.body'], { encoding: 'utf8' })
        : process.env.MEH_NOTES;
      console.log(`${to === 'team' ? 'The team' : GROUP} has build ${build}. ${await offer(store, { version, build, to, notes, channel })}`);
    } else {
      throw new Error("don't know what to do: has or offer");
    }
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
