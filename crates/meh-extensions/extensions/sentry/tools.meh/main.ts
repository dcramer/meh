import { extension, ui, type Choice, type Json, type Refused, type Typed } from "meh";

type Organization = { slug: string; links: { regionUrl: string } };
type Project = { id: string; slug: string };
type Team = { slug: string; isMember: boolean; access: string[] };
type Sent = { region: string; organization: string; project: string; slug: string };
type New = { creates_in: string; team?: string };
type Place = { region: string; organization: string; team: string };

const LONGEST_NAME = 50;
const WHO_READS = "Best one just for this. Whoever can open it can read your threads.";

const part = encodeURIComponent;

const projectsOf = ({ slug, links }: Organization) =>
  `${links.regionUrl}/api/0/organizations/${part(slug)}/projects/?collapse=latestDeploys&collapse=unusedFeatures`;

const teamsOf = ({ slug, links }: Organization) => `${links.regionUrl}/api/0/organizations/${part(slug)}/teams/?detailed=0`;

const keysOf = ({ region, organization, project }: Sent) =>
  `${region}/api/0/projects/${part(organization)}/${part(project)}/keys/?status=active`;

const destinationOf = (value: Sent) => ({ url: keysOf(value), pointer: "/0/dsn/public", label: `${value.organization}/${value.slug}`, value });

const creates = ({ isMember, access }: Team) => isMember || access.includes("project:write");

const notListed = (slug: string, what: string, { status, message }: Refused) => {
  const isClosed = status === 401 || status === 403;
  return { all: [], why: isClosed ? `Your sign-in can't see ${slug}'s ${what}.` : `Couldn't load ${slug}'s ${what}. ${message}.`, failed: !isClosed };
};

const listed = async <T>(slug: string, what: string, all: Promise<T[]>): Promise<{ all: T[]; why: string; failed: boolean }> =>
  all.then(
    (all) => ({ all, why: "", failed: false }),
    (error) => notListed(slug, what, error),
  );

const slugOf = (name: string) =>
  name
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "");

const saidBy = (json: Json | undefined): string | undefined => {
  if (typeof json === "string") return json;
  if (!json || typeof json !== "object") return undefined;
  if (!Array.isArray(json) && typeof json.detail === "string") return json.detail;
  return Object.values(json).map(saidBy).find(Boolean);
};

const whyNotMade = (slug: string, { organization }: Place, error: Refused) => {
  if (error.status === 409) return new Error(`${organization} already has a project called ${slug}. Choose another name`);
  if (error.status === undefined || error.status === 401) return error;
  const why = (saidBy(error.json) ?? error.message).replace(/\.$/, "");
  return new Error(error.status === 403 ? `${why}. Create it in Sentry, then pick it here` : why);
};

export default extension<Json, string | New>({
  async settings({ account, sends_to, get }, at) {
    if (!account.signed_in) {
      return ui.quiet(sends_to ? `Your threads still go to ${sends_to.label}. Sign in to change that.` : "Sign in to choose where your threads are sent.");
    }
    const organizations = await get<Organization[]>("https://sentry.io/api/0/organizations/");
    const sent = sends_to?.value as Sent | undefined;
    const isNew = typeof at === "object";
    const wanted = isNew ? at.creates_in : (at ?? sent?.organization);
    const organization = organizations.find(({ slug }) => slug === wanted) ?? organizations[0];
    if (!organization) return ui.quiet("You're in no organization.");

    const { slug, links } = organization;
    const [projects, teams] = await Promise.all([
      listed(slug, "projects", get<Project[]>(projectsOf(organization))),
      isNew ? listed(slug, "teams", get<Team[]>(teamsOf(organization))) : undefined,
    ]);
    const all = projects.all.map((it): Sent => ({ region: links.regionUrl, organization: slug, project: it.id, slug: it.slug }));
    const now = all.find((it) => it.organization === sent?.organization && it.project === sent?.project);
    const choices: Choice[] = all.map((value) => ({ label: value.slug, value }));
    if (sends_to && !now) choices.unshift(sends_to);
    const create = projects.why ? undefined : { label: "New project for threads", value: { creates_in: slug } };
    const chosen = isNew ? create?.value : (now ?? sends_to?.value);

    const usable = teams?.all.filter(creates).map((it) => it.slug) ?? [];
    const team = usable.length === 1 ? usable[0] : usable.find((it) => isNew && it === at.team);
    const isIn = (team: string): New => ({ creates_in: slug, team });
    const about: Place | undefined = team ? { region: links.regionUrl, organization: slug, team } : undefined;
    const none = isNew ? !usable.length && `No team in ${slug} lets you create projects.` : !all.length && `${slug} has no projects yet.`;
    const why = projects.why || teams?.why || none;
    return ui.column(
      ui.pick("Organization", organizations.map(({ slug }) => ({ label: slug, value: slug })), { chosen: slug }),
      (choices.length > 0 || create) &&
        ui.pick("Project for your threads", choices, { chosen, does: "send", none: "Off", create, detail: isNew || !sends_to ? WHO_READS : undefined }),
      create &&
        usable.length > 0 &&
        ui.pick("Team", usable.map((it) => ({ label: it, value: isIn(it) })), { chosen: team && isIn(team), detail: "It gets the project." }),
      create && about && ui.buttons(ui.button("Create", "create", { about, ask: { label: "Name", initial: "meh-thread-transcripts" } })),
      why && ui.quiet(why),
      (projects.failed || teams?.failed) && ui.buttons(ui.button("Try again", "again")),
    );
  },
  settings_actions: {
    again() {},
    async send({ send_threads_to }, picked?: Choice<Sent>) {
      return send_threads_to(picked && destinationOf(picked.value));
    },
    async create({ post, send_threads_to }, { text: name, about }: Typed<Place>) {
      const { region, organization, team } = about!;
      if (name.length > LONGEST_NAME) throw new Error(`A project's name has ${LONGEST_NAME} characters at most`);
      const slug = slugOf(name);
      if (!/[a-z]/.test(slug)) throw new Error("A project's name needs a letter from a to z");
      const made = await post<Project>(`${region}/api/0/teams/${part(organization)}/${part(team)}/projects/`, {
        name,
        slug,
        platform: "other",
        default_rules: false,
      }).catch((error: Refused) => {
        throw whyNotMade(slug, about!, error);
      });
      await send_threads_to(destinationOf({ region, organization, project: made.id, slug: made.slug })).catch((error: Error) => {
        throw new Error(`${made.slug} was created, but your threads don't go there. ${error.message}`);
      });
    },
  },
});
