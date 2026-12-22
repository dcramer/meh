import { existsSync, readFileSync } from 'node:fs';
import { setTimeout as after } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';
import { ownStore } from './app-store.mjs';

const GROUP = 'Beta';
const LONGEST_NOTES = 4000;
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

export async function find(store, app, { version, build }) {
  const asked = new URLSearchParams({ 'filter[app]': app, 'filter[version]': build, 'filter[preReleaseVersion.version]': version, 'filter[preReleaseVersion.platform]': 'IOS', include: 'buildBetaDetail,betaGroups' });
  const { data, included = [] } = await store.ask('GET', `/v1/builds?${asked}`);
  if (!data?.length) return null;
  const detail = included.find((one) => one.type === 'buildBetaDetails');
  const groups = included.filter((one) => one.type === 'betaGroups').map((one) => one.id);
  return { id: data[0].id, processing: data[0].attributes.processingState, detail: detail?.id, outside: detail?.attributes.externalBuildState, groups };
}

export async function has(store, about) {
  const app = await store.app();
  if (await find(store, app, about)) return true;
  const asked = new URLSearchParams({ 'filter[cfBundleVersion]': about.build, 'filter[cfBundleShortVersionString]': about.version, 'filter[platform]': 'IOS' });
  const { data = [] } = await store.ask('GET', `/v1/apps/${app}/buildUploads?${asked}`);
  return data.some((one) => ON_ITS_WAY.includes(one.attributes.state?.state));
}

export async function offer(store, { version, build, notes, rest = after, now = Date.now }) {
  const app = await store.app();
  const group = await store.group(app, GROUP);
  const until = now() + PROCESSED_WITHIN;
  const processed = async () => {
    for (;;) {
      const its = await find(store, app, { version, build });
      if (its && its.processing !== 'PROCESSING' && (its.processing !== 'VALID' || (its.outside && its.outside !== 'PROCESSING'))) return its;
      if (now() > until) throw new Error(`Apple hasn't processed build ${build} within an hour. Run this again later: it won't be uploaded twice`);
      await rest(LOOK_EVERY);
    }
  };
  const its = await processed();
  if (its.processing !== 'VALID') throw new Error(`Apple couldn't use build ${build}: ${its.processing}. It sent an email that says why`);

  const said = await store.ask('GET', `/v1/builds/${its.id}/betaBuildLocalizations`);
  const attributes = { whatsNew: notes.slice(0, LONGEST_NOTES) };
  const english = said.data?.find((one) => one.attributes.locale === 'en-US');
  if (!english) await store.ask('POST', '/v1/betaBuildLocalizations', { data: { type: 'betaBuildLocalizations', attributes: { ...attributes, locale: 'en-US' }, relationships: { build: { data: { type: 'builds', id: its.id } } } } });
  else if (english.attributes.whatsNew !== attributes.whatsNew) await store.ask('PATCH', `/v1/betaBuildLocalizations/${english.id}`, { data: { type: 'betaBuildLocalizations', id: english.id, attributes } });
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
      return SAYS[BEHIND];
    }
  }
  if (!SAYS[outside]) throw new Error(`TestFlight doesn't give build ${build} to anybody outside: ${outside}`);
  return SAYS[outside];
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const [step, version, build, commit] = process.argv.slice(2);
    const store = ownStore();
    if (step === 'has') {
      console.log((await has(store, { version, build })) ? 'yes' : 'no');
    } else if (step === 'offer') {
      const written = `release-notes/${version}.md`;
      const notes = process.env.MEH_BUILT_FOR === 'production' && existsSync(written) ? readFileSync(written, 'utf8') : `A nightly, made from ${commit}.`;
      console.log(`${GROUP} has build ${build}. ${await offer(store, { version, build, notes })}`);
    } else {
      throw new Error("don't know what to do: has or offer");
    }
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
