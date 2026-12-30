import { extension, ui, type Artifact, type ArtifactPanel, type ClickedArtifact, type Json } from "meh";

type SavedPublication = {
  host: string;
  token: string;
  manage_token: string;
  url: string;
  published_version: number;
  published_state_rev: number;
  included_state: boolean;
  published_at_ms: number;
  expires_at_ms: number;
};

type At = {
  include_state?: boolean;
};

type PublishReply = {
  token?: string;
  manage_token?: string;
  url?: string;
  expires_at_ms?: number;
  error?: string;
};

const DAY_MS = 24 * 60 * 60 * 1000;
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

function activeHost(artifact: Artifact): string {
  const host = artifact.hosts[0];
  if (!host) throw new Error("No publishing host is configured");
  return host;
}

function readSaved(artifact: Artifact): SavedPublication | null {
  const raw = artifact.saved;
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const rec = raw as Record<string, Json>;
  if (
    typeof rec.host !== "string" ||
    typeof rec.token !== "string" ||
    typeof rec.manage_token !== "string" ||
    typeof rec.url !== "string" ||
    typeof rec.published_version !== "number" ||
    typeof rec.expires_at_ms !== "number"
  ) {
    return null;
  }
  if (rec.host !== artifact.hosts[0]) return null;
  return {
    host: rec.host,
    token: rec.token,
    manage_token: rec.manage_token,
    url: rec.url,
    published_version: rec.published_version,
    published_state_rev: typeof rec.published_state_rev === "number" ? rec.published_state_rev : 0,
    included_state: rec.included_state !== false,
    published_at_ms: typeof rec.published_at_ms === "number" ? rec.published_at_ms : 0,
    expires_at_ms: rec.expires_at_ms,
  };
}

function isOutdated(artifact: Artifact, saved: SavedPublication): boolean {
  if (artifact.version !== saved.published_version) return true;
  if (saved.included_state && artifact.state_rev !== saved.published_state_rev) return true;
  return false;
}

function formatDate(ms: number): string {
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "In 30 days";
  return `${MONTHS[d.getUTCMonth()]} ${d.getUTCDate()}, ${d.getUTCFullYear()}`;
}

function isNonEmptyObject(value: Json): boolean {
  return Boolean(value && typeof value === "object" && !Array.isArray(value) && Object.keys(value).length > 0);
}

function includeStateFrom(about: Json | undefined, fallback: boolean): boolean {
  if (about && typeof about === "object" && !Array.isArray(about)) {
    const val = (about as Record<string, Json>).include_state;
    if (typeof val === "boolean") return val;
  }
  return fallback;
}

async function publishFresh(artifact: ClickedArtifact, includeState: boolean) {
  const host = activeHost(artifact);
  const bundle = await artifact.bundle({ include_state: includeState });
  const res = await artifact.http.post<PublishReply>(`https://${host}/api/publish`, undefined, {
    body_handle: bundle.handle,
    compress: "gzip",
  });
  const reply = res.json;
  if (res.status < 200 || res.status >= 300 || !reply?.token || !reply.manage_token || !reply.url) {
    throw new Error(reply?.error || `${host} answered ${res.status}`);
  }
  const now = Date.now();
  const saved: SavedPublication = {
    host,
    token: reply.token,
    manage_token: reply.manage_token,
    url: reply.url,
    published_version: artifact.version,
    published_state_rev: artifact.state_rev,
    included_state: includeState,
    published_at_ms: now,
    expires_at_ms: reply.expires_at_ms ?? now + 30 * DAY_MS,
  };
  await artifact.save(saved);
  return saved;
}

const LIVE_API_PATTERNS: readonly [string, RegExp][] = [
  ["meh.devices", /\bmeh\.devices\b/],
  ["meh.threads", /\bmeh\.threads\b/],
  ["meh.sendMessage", /\bmeh\.sendMessage\b/],
  ["meh.prompt", /\bmeh\.prompt\b/],
  ["meh.host.call", /\bmeh\.host\.call\b/],
  ["meh.query", /\bmeh\.query\b/],
  ["meh.subscribe", /\bmeh\.subscribe\b/],
];

async function detectLiveWarnings(artifact: Artifact): Promise<string[]> {
  const files = await artifact.files();
  const found = new Set<string>();
  for (const file of files) {
    if (file.bytes > 512 * 1024) continue;
    const lower = file.path.toLowerCase();
    if (!lower.endsWith(".html") && !lower.endsWith(".htm") && !lower.endsWith(".js") && !lower.endsWith(".mjs")) {
      continue;
    }
    const content = await artifact.read(file.path);
    if (!("text" in content)) continue;
    for (const [name, re] of LIVE_API_PATTERNS) {
      if (re.test(content.text)) found.add(name);
    }
  }
  if (found.size === 0) return [];
  return [
    `Uses live Meh APIs (${Array.from(found).sort().join(", ")}) which are unavailable in public snapshots.`,
  ];
}

const artifactPanel: ArtifactPanel<At> = {
  glance(artifact) {
    const saved = readSaved(artifact);
    if (!saved || Date.now() >= saved.expires_at_ms) return { says: "Share" };
    if (isOutdated(artifact, saved)) {
      return { says: "Public · outdated", tone: "warn" };
    }
    return { says: "Public", tone: "good" };
  },

  async render(artifact, at) {
    const host = artifact.hosts[0] ?? "mehusercontent.com";
    const saved = readSaved(artifact);
    const active = saved && Date.now() < saved.expires_at_ms ? saved : null;

    if (active) {
      const outdated = isOutdated(artifact, active);
      const versionChanged = artifact.version !== active.published_version;
      const status = outdated
        ? versionChanged
          ? `v${active.published_version} (v${artifact.version} has unpublished changes)`
          : `v${active.published_version} (unpublished data changes)`
        : `Public (v${active.published_version})`;
      const facts: Record<string, string> = {
        Status: status,
        Link: active.url,
        Data: active.included_state ? "Included" : "Excluded",
        Expires: formatDate(active.expires_at_ms),
      };
      const updateLabel = versionChanged ? `Update link to v${artifact.version}` : "Update link";
      const primaryRow = outdated
        ? ui.buttons(
            ui.button(updateLabel, "update", {
              about: { include_state: active.included_state },
              primary: true,
            }),
            ui.copy("Copy link", active.url),
            ui.link("Open", active.url),
          )
        : ui.buttons(
            ui.copy("Copy link", active.url, { primary: true }),
            ui.link("Open", active.url),
          );
      const secondaryRow = outdated
        ? ui.buttons(
            ui.button("Publish as new link", "publish", {
              about: { include_state: active.included_state },
            }),
            ui.button("Unpublish", "unpublish", {
              confirm: "Take down this public link? Changes propagate within about a minute.",
            }),
          )
        : ui.buttons(
            ui.button("Extend 30 days", "update", {
              about: { include_state: active.included_state },
            }),
            ui.button("Publish as new link", "publish", {
              about: { include_state: active.included_state },
            }),
            ui.button("Unpublish", "unpublish", {
              confirm: "Take down this public link? Changes propagate within about a minute.",
            }),
          );
      return ui.column(ui.facts(facts, { code: ["Link"] }), primaryRow, secondaryRow);
    }

    const includeState = typeof at?.include_state === "boolean" ? at.include_state : true;
    const state = await artifact.state();
    const hasState = isNonEmptyObject(state);
    const stateKb = hasState ? Math.max(1, Math.round(JSON.stringify(state).length / 1024)) : 0;
    const warnings = await detectLiveWarnings(artifact);

    return ui.column(
      ui.quiet(
        `Anyone with the secret link on ${host} can view a static snapshot of this artifact (v${artifact.version}). Links expire after 30 days.`,
      ),
      warnings.length > 0 ? ui.quiet(`Note: ${warnings.join(" ")}`) : null,
      hasState
        ? ui.pick(
            "Data",
            [
              { label: `Include current data (${stateKb} KB)`, value: { include_state: true } },
              { label: "Exclude data (empty template)", value: { include_state: false } },
            ],
            { chosen: { include_state: includeState } },
          )
        : null,
      ui.buttons(
        ui.button("Publish & copy link", "publish", {
          about: { include_state: includeState },
          primary: true,
        }),
      ),
    );
  },

  actions: {
    async publish(artifact, about) {
      const includeState = includeStateFrom(about, true);
      const saved = await publishFresh(artifact, includeState);
      return { copy: saved.url, toast: "Published and copied link" };
    },

    async update(artifact, about) {
      const existing = readSaved(artifact);
      const includeState = includeStateFrom(about, existing?.included_state ?? true);
      if (!existing) {
        const saved = await publishFresh(artifact, includeState);
        return { copy: saved.url, toast: "Published and copied link" };
      }
      const host = activeHost(artifact);
      const bundle = await artifact.bundle({ include_state: includeState });
      const res = await artifact.http.put<PublishReply>(
        `https://${host}/api/publish/${existing.token}`,
        undefined,
        {
          headers: { Authorization: `Bearer ${existing.manage_token}` },
          body_handle: bundle.handle,
          compress: "gzip",
        },
      );
      if (res.status === 404) {
        const fresh = await publishFresh(artifact, includeState);
        return { copy: fresh.url, toast: "Previous link expired — published new link and copied" };
      }
      const reply = res.json;
      if (res.status < 200 || res.status >= 300) {
        throw new Error(reply?.error || `${host} answered ${res.status}`);
      }
      const now = Date.now();
      const updated: SavedPublication = {
        ...existing,
        published_version: artifact.version,
        published_state_rev: artifact.state_rev,
        included_state: includeState,
        published_at_ms: now,
        expires_at_ms: reply?.expires_at_ms ?? now + 30 * DAY_MS,
      };
      await artifact.save(updated);
      return { toast: `Updated public link to v${artifact.version}` };
    },

    async unpublish(artifact) {
      const existing = readSaved(artifact);
      if (!existing) return { toast: "Already unpublished" };
      const host = activeHost(artifact);
      const res = await artifact.http.delete<PublishReply>(
        `https://${host}/api/publish/${existing.token}`,
        { headers: { Authorization: `Bearer ${existing.manage_token}` } },
      );
      if (res.status !== 404 && (res.status < 200 || res.status >= 300)) {
        throw new Error(res.json?.error || `${host} answered ${res.status}`);
      }
      await artifact.save(undefined);
      return { toast: "Unpublished artifact" };
    },
  },
};

export default extension({ artifact: artifactPanel });
