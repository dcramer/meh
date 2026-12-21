import { explores, hears } from './sentrys_spans.mjs';

const SENTRY = 'https://sentry.io';
const REGIONS = { us: 'https://us.sentry.io', de: 'https://de.sentry.io' };
const PAGE = 100;

const NAMES = ['calculator', 'checkout', 'emails', 'gateway', 'ios-app', 'landing-page', 'payments', 'search', 'warehouse', 'website', 'worker'];

const team = (slug, isMember = true, access = ['project:read', 'team:read']) => ({ slug, isMember, access });

const ORGANIZATIONS = [
  { id: '1', slug: 'acme', region: 'us', projects: NAMES },
  { id: '2', slug: 'acme-berlin', region: 'de', projects: Array.from({ length: 120 }, (_, at) => `service-${String(at + 1).padStart(3, '0')}`) },
  { id: '3', slug: 'acme-closed', region: 'us', needs: 'sso', projects: ['secrets'] },
  { id: '4', slug: 'acme-down', region: 'us', needs: 'luck', projects: ['pager'] },
  { id: '5', slug: 'acme-new', region: 'us', projects: [] },
  { id: '6', slug: 'acme-relay', region: 'us', relay: 'relay.acme.example', projects: ['behind-a-relay'] },
  { id: '7', slug: 'acme-refused', region: 'us', needs: 'key', projects: ['key-turned-off'] },
  { id: '8', slug: 'acme-slow', region: 'us', projects: ['patience'] },
  { id: '9', slug: 'acme-teamless', region: 'us', projects: ['lonely'] },
];

const TEAMS = {
  acme: [team('mobile', false), team('platform'), team('web'), team('infrastructure', false, ['project:read', 'project:write'])],
  'acme-berlin': [team('berlin')],
  'acme-down': [team('pager')],
  'acme-new': [team('everyone')],
  'acme-relay': [team('relay')],
  'acme-refused': [team('managed')],
  'acme-slow': [team('patience')],
};

const PROJECTS = ORGANIZATIONS.flatMap((organization) => organization.projects.map((slug, at) => ({ id: `${organization.id}0${at + 1}`, slug, organization })));

const publicKey = ({ id }) => id.padStart(32, 'a');
const ingest = ({ id, region, relay }) => relay ?? `o${id}.ingest.${region}.sentry.io`;

export const hosts = () => [...Object.values(REGIONS).map((url) => new URL(url).host), ...ORGANIZATIONS.map(ingest).filter((host) => host.endsWith('.sentry.io'))];

let isDown = true;

const detail = (status, words) => ({ status, body: { detail: words } });
const gone = () => detail(404, 'The requested resource does not exist');

const needsOneOf = (granted, ...scopes) => {
  const has = new Set(granted.flatMap((scope) => (scope.endsWith(':write') && /^(org|project|team|event|member|alerts):/.test(scope) ? [scope, scope.replace(':write', ':read')] : [scope])));
  return scopes.some((scope) => has.has(scope)) ? undefined : detail(403, 'You do not have permission to perform this action.');
};

function paged(all, at, most = PAGE) {
  const per = Number(at.searchParams.get('per_page') ?? most);
  if (!(per > 0 && per <= PAGE)) return detail(400, `Invalid per_page value. Must be between 1 and ${PAGE}.`);
  const start = Number(at.searchParams.get('cursor')?.split(':')[1] ?? 0);
  const link = (rel, cursor, results) => {
    const to = new URL(at.pathname + at.search, SENTRY);
    to.searchParams.set('cursor', `0:${cursor}:${rel === 'previous' ? 1 : 0}`);
    return `<${to}>; rel="${rel}"; results="${results}"; cursor="${to.searchParams.get('cursor')}"`;
  };
  const links = [link('previous', Math.max(0, start - per), start > 0), link('next', start + per, start + per < all.length)];
  return { status: 200, body: all.slice(start, start + per), headers: { link: links.join(', ') } };
}

const listed = ({ id, slug, region }) => ({ id, slug, name: slug, status: { id: 'active', name: 'active' }, isEarlyAdopter: false, require2FA: false, links: { organizationUrl: `https://${slug}.sentry.io`, regionUrl: REGIONS[region] } });

function keysOf(project) {
  const [key, at] = [publicKey(project), ingest(project.organization)];
  const dsn = (user) => `https://${user}@${at}/${project.id}`;
  return { id: key, name: 'Default', label: 'Default', public: key, secret: 'never-shown', projectId: Number(project.id), isActive: true, rateLimit: null, dsn: { secret: dsn(`${key}:never-shown`), public: dsn(key) } };
}

function turnsAway(organization) {
  if (organization.needs === 'sso') return { status: 401, body: { detail: { code: 'sso-required', message: 'Must login via SSO', extra: { loginUrl: `/auth/login/${organization.slug}/`, organizationSlug: organization.slug } } } };
  if (organization.needs === 'luck' && isDown) {
    isDown = false;
    return detail(503, 'Service temporarily unavailable.');
  }
  return undefined;
}

const RESERVED = ['api', 'new', 'projects', 'settings', 'teams'];

function creates(organization, team, sent) {
  const its = (TEAMS[organization.slug] ?? []).find(({ slug }) => slug === team);
  if (!its) return gone();
  if (!its.isMember && !its.access.includes('project:write')) return detail(403, 'You do not have permission to perform this action.');
  if (organization.needs === 'key') return detail(403, 'Your organization has disabled this feature for members.');
  const { name, slug, platform, default_rules: rules } = sent;
  if (!name || name.length > 50) return { status: 400, body: { name: ['Ensure this field has no more than 50 characters.'] } };
  if (RESERVED.includes(name)) return { status: 400, body: { name: [`The name "${name}" is reserved and not allowed.`] } };
  if (!/^(?!\d+$)[a-z0-9_-]{1,100}$/.test(slug) || platform !== 'other' || rules !== false) return { status: 400, body: { slug: ['Enter a valid slug.'] } };
  if (PROJECTS.some((it) => it.organization === organization && it.slug === slug)) return detail(409, 'A project with this slug already exists.');
  const project = { id: `${organization.id}9${PROJECTS.length}`, slug, organization };
  PROJECTS.push(project);
  if (name.includes('lost')) return { status: 502, body: {} };
  return { status: 201, body: { id: project.id, slug, name, platform, status: 'active' } };
}

export function writes(at, granted, body) {
  const [, slug, team] = at.pathname.match(/^\/api\/0\/teams\/([^/]+)\/([^/]+)\/projects\/$/) ?? [];
  const organization = ORGANIZATIONS.find((it) => it.slug === slug && [SENTRY, REGIONS[it.region]].includes(at.origin));
  if (!organization) return gone();
  return turnsAway(organization) ?? needsOneOf(granted, 'project:write', 'project:admin') ?? creates(organization, team, JSON.parse(body));
}

export function reads(at, granted) {
  const { host, pathname, searchParams } = at;
  if (host === 'sentry.io' && pathname === '/api/0/organizations/') return needsOneOf(granted, 'org:read', 'org:write', 'org:admin') ?? paged(ORGANIZATIONS.map(listed), at);
  const [, explored, what] = pathname.match(/^\/api\/0\/organizations\/([^/]+)\/(events|events-timeseries)\/$/) ?? [];
  const [, whose] = pathname.match(/^\/api\/0\/organizations\/([^/]+)\/teams\/$/) ?? [];
  const [, slug = whose ?? explored, name] = pathname.match(/^\/api\/0\/organizations\/([^/]+)\/projects\/$/) ?? pathname.match(/^\/api\/0\/projects\/([^/]+)\/([^/]+)\/keys\/$/) ?? [];
  const organization = ORGANIZATIONS.find((it) => it.slug === slug && [SENTRY, REGIONS[it.region]].includes(at.origin));
  if (!organization) return gone();
  const refused = turnsAway(organization);
  if (refused) return refused;
  const its = PROJECTS.filter((project) => project.organization === organization);
  if (explored) {
    const project = its.find(({ id }) => id === searchParams.get('project'));
    return needsOneOf(granted, 'org:read', 'org:write', 'org:admin') ?? (project ? explores(what, project, searchParams) : gone());
  }
  if (whose) {
    const all = (TEAMS[whose] ?? []).map((it, at) => ({ ...it, id: `${organization.id}${at}`, name: it.slug, hasAccess: true, memberCount: 3 }));
    return needsOneOf(granted, 'org:read', 'org:write', 'team:read', 'team:write') ?? paged(all, at);
  }
  if (!name) {
    const all = its.map(({ id, slug }) => ({ id, slug, name: slug, platform: null, isBookmarked: false, isMember: true, hasAccess: true, status: 'active' }));
    return needsOneOf(granted, 'org:read', 'org:write', 'org:admin', 'project_meta:read') ?? paged(all, at);
  }
  const project = its.find(({ id, slug }) => id === name || slug === name);
  if (!project) return gone();
  const status = searchParams.get('status');
  const keys = status === 'active' || status === null ? [keysOf(project)] : [];
  return needsOneOf(granted, 'project:read', 'project:write', 'project:admin') ?? paged(keys, at, 10);
}

export function takes(at, headers, bytes) {
  const [, id] = at.pathname.match(/^\/api\/(\d+)\/integration\/otlp\/v1\/traces$/) ?? [];
  const project = PROJECTS.find((it) => it.id === id && ingest(it.organization) === at.host);
  if (!project) return gone();
  if (headers.authorization) return detail(403, 'an account has no place here');
  if (headers['x-sentry-auth'] !== `sentry sentry_key=${publicKey(project)}`) return detail(401, 'bad key');
  if (project.organization.needs === 'key') return detail(403, 'event submission rejected with_reason: ProjectId');
  if (headers['content-type'] !== 'application/x-protobuf' || !bytes.length) return detail(415, 'not traces');
  hears(bytes);
  return { status: 200, body: {} };
}
