import { extension, ui, type Choice, type Json } from "meh";

type Organization = { slug: string; links: { regionUrl: string } };
type Project = { id: string; slug: string };
type Sent = { region: string; organization: string; project: string; slug: string };

const part = encodeURIComponent;

const projectsOf = ({ slug, links }: Organization) =>
  `${links.regionUrl}/api/0/organizations/${part(slug)}/projects/?collapse=latestDeploys&collapse=unusedFeatures`;

const keysOf = ({ region, organization, project }: Sent) =>
  `${region}/api/0/projects/${part(organization)}/${part(project)}/keys/?status=active`;

const listed = (slug: string, projects: Project[]) => ({ projects, why: projects.length ? "" : `${slug} has no projects.`, failed: false });

const notListed = (slug: string, { status, message }: Error & { status?: number }) => {
  const isClosed = status === 401 || status === 403;
  return { projects: [], why: isClosed ? `Your sign-in can't see ${slug}'s projects.` : `Couldn't load ${slug}'s projects. ${message}.`, failed: !isClosed };
};

export default extension<Json, string>({
  async settings({ account, sends_to, get }, at) {
    if (!account.signed_in) {
      return ui.quiet(sends_to ? `Your threads still go to ${sends_to.label}. Sign in to change that.` : "Sign in to choose where your threads are sent.");
    }
    const organizations = await get<Organization[]>("https://sentry.io/api/0/organizations/");
    const sent = sends_to?.value as Sent | undefined;
    const wanted = at ?? sent?.organization;
    const organization = organizations.find(({ slug }) => slug === wanted) ?? organizations[0];
    if (!organization) return ui.quiet("You're in no organization.");

    const { slug, links } = organization;
    const { projects, why, failed } = await get<Project[]>(projectsOf(organization)).then(
      (projects) => listed(slug, projects),
      (error) => notListed(slug, error),
    );
    const all = projects.map((it): Sent => ({ region: links.regionUrl, organization: slug, project: it.id, slug: it.slug }));
    const now = all.find((it) => it.organization === sent?.organization && it.project === sent?.project);
    const choices: Choice[] = all.map((value) => ({ label: value.slug, value }));
    if (sends_to && !now) choices.unshift(sends_to);
    return ui.column(
      ui.pick("Organization", organizations.map(({ slug }) => ({ label: slug, value: slug })), { chosen: slug }),
      choices.length > 0 && ui.pick("Project for your threads", choices, { chosen: now ?? sends_to?.value, does: "send", none: "Off" }),
      why && ui.quiet(why),
      failed && ui.buttons(ui.button("Try again", "again")),
    );
  },
  settings_actions: {
    again() {},
    async send({ send_threads_to }, picked?: Choice<Sent>) {
      if (!picked) return send_threads_to(undefined);
      const { value } = picked;
      return send_threads_to({ url: keysOf(value), pointer: "/0/dsn/public", label: `${value.organization}/${value.slug}`, value });
    },
  },
});
