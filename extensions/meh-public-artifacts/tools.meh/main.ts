import {
  extension,
  ui,
  type Artifact,
  type ArtifactPanel,
  type ClickedArtifact,
  type Json,
  type ReadOnlyToolContext,
  type ToolContext,
  type ToolPromptHint,
} from "meh";

type SavedPublication = {
  host: string;
  token: string;
  manage_token?: string;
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
    ...(typeof rec.manage_token === "string" ? { manage_token: rec.manage_token } : {}),
    url: rec.url,
    published_version: rec.published_version,
    published_state_rev: typeof rec.published_state_rev === "number" ? rec.published_state_rev : 0,
    included_state: rec.included_state !== false,
    published_at_ms: typeof rec.published_at_ms === "number" ? rec.published_at_ms : 0,
    expires_at_ms: rec.expires_at_ms,
  };
}

function liveLink(artifact: Artifact): SavedPublication | null {
  const saved = readSaved(artifact);
  return saved && Date.now() < saved.expires_at_ms ? saved : null;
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

const PUBLISHING_MS = 5 * 60 * 1000;
const SIGN_IN_FIRST =
  "The person has to sign in before you can publish or change a link. Ask them to open this artifact’s Share publicly in meh and sign in there, then try again.";
const BUSY = "This artifact is already being published or changed. Try again in a moment.";

function isSignedOut(artifact: Artifact): boolean {
  return artifact.account?.signed_in === false;
}

function canUnpublish(artifact: Artifact, saved: SavedPublication): boolean {
  return saved.manage_token !== undefined || !isSignedOut(artifact);
}

function savedLink(artifact: Artifact): string {
  const saved = readSaved(artifact);
  return saved ? `${saved.token} ${saved.published_at_ms}` : "none";
}

async function oneAtATime<T>(artifact: ClickedArtifact, run: () => Promise<T>): Promise<T> {
  const { cache } = artifact;
  if (!cache) throw new Error("Update meh on your gateway to publish or change this link.");
  const lock = `publishing/${artifact.id}`;
  const latest = `latest/${artifact.id}`;
  const until = { ttl_ms: PUBLISHING_MS };
  const run_id = artifact.idempotency_key ?? null;
  if (!(await cache.add(lock, run_id, until))) {
    const resumes = run_id !== null && (await cache.get(lock)) === run_id;
    if (!resumes) throw new Error(BUSY);
    await cache.set(lock, run_id, until);
  }
  const changed = await cache.get(latest);
  if (changed !== undefined && changed !== savedLink(artifact)) {
    await cache.delete(lock);
    throw new Error(BUSY);
  }
  try {
    return await run();
  } finally {
    const noted = cache.set(latest, savedLink(artifact), until);
    await noted.then(() => cache.delete(lock)).catch(() => {});
  }
}

async function publishFresh(artifact: ClickedArtifact, includeState: boolean, replaced?: SavedPublication | null) {
  const host = activeHost(artifact);
  const bundle = await artifact.bundle({ include_state: includeState });
  const headers = artifact.idempotency_key
    ? { "Idempotency-Key": artifact.idempotency_key }
    : undefined;
  const res = await artifact.http.post<PublishReply>(`https://${host}/api/publish`, undefined, {
    headers,
    body_handle: bundle.handle,
    compress: "gzip",
  });
  const reply = res.json;
  if (res.status < 200 || res.status >= 300 || !reply?.token || !reply.url) {
    throw new Error(reply?.error || `${host} answered ${res.status}`);
  }
  const now = Date.now();
  const saved: SavedPublication = {
    host,
    token: reply.token,
    url: reply.url,
    published_version: artifact.version,
    published_state_rev: artifact.state_rev,
    included_state: includeState,
    published_at_ms: now,
    expires_at_ms: reply.expires_at_ms ?? now + 30 * DAY_MS,
  };
  if (replaced) {
    try {
      await deletePublication(artifact, replaced);
    } catch (error) {
      await deletePublication(artifact, saved);
      throw error;
    }
  }
  await artifact.save(saved);
  return saved;
}

async function deletePublication(artifact: ClickedArtifact, existing: SavedPublication) {
  const res = await artifact.http.delete<PublishReply>(
    `https://${existing.host}/api/publish/${existing.token}`,
    existing.manage_token ? { headers: { "X-Manage-Token": existing.manage_token } } : undefined,
  );
  const isGone = res.status === 404 || res.status === 410;
  if (!isGone && (res.status < 200 || res.status >= 300)) {
    throw new Error(res.json?.error || `${existing.host} answered ${res.status}`);
  }
}

type Updated = { saved: SavedPublication; is_new: boolean };

async function updateInPlace(
  artifact: ClickedArtifact,
  existing: SavedPublication,
  includeState: boolean,
): Promise<Updated> {
  const publishesNew = async (replaced?: SavedPublication) => ({
    saved: await publishFresh(artifact, includeState, replaced),
    is_new: true,
  });
  if (existing.manage_token) return publishesNew(existing);
  const host = activeHost(artifact);
  const bundle = await artifact.bundle({ include_state: includeState });
  const res = await artifact.http.put<PublishReply>(`https://${host}/api/publish/${existing.token}`, undefined, {
    body_handle: bundle.handle,
    compress: "gzip",
  });
  if (res.status === 404) return publishesNew();
  const reply = res.json;
  if (res.status === 410) await artifact.save(undefined);
  if (res.status < 200 || res.status >= 300) {
    throw new Error(reply?.error || `${host} answered ${res.status}`);
  }
  const now = Date.now();
  const saved: SavedPublication = {
    ...existing,
    published_version: artifact.version,
    published_state_rev: artifact.state_rev,
    included_state: includeState,
    published_at_ms: now,
    expires_at_ms: reply?.expires_at_ms ?? now + 30 * DAY_MS,
  };
  await artifact.save(saved);
  return { saved, is_new: false };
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
    `Uses live meh APIs (${Array.from(found).sort().join(", ")}) which aren't available in public snapshots.`,
  ];
}

const signIn = ui.sign_in("Sign in with GitHub", { primary: true });

const artifactPanel: ArtifactPanel<At> = {
  glance(artifact) {
    const active = liveLink(artifact);
    if (!active) return { says: "Share" };
    if (isOutdated(artifact, active)) {
      return { says: "Public · outdated", tone: "warn" };
    }
    return { says: "Public", tone: "good" };
  },

  async render(artifact, at) {
    const host = artifact.hosts[0] ?? "mehusercontent.com";
    const active = liveLink(artifact);

    if (active) {
      const outdated = isOutdated(artifact, active);
      const versionChanged = artifact.version !== active.published_version;
      const dataLabel = active.included_state ? "Data included" : "Data excluded";
      const detail = `${dataLabel} · Expires ${formatDate(active.expires_at_ms)}`;
      const status = outdated
        ? ui.status(`Outdated · v${active.published_version}`, { tone: "warn", detail })
        : ui.status(`Public · v${active.published_version}`, { tone: "good", detail });
      const linkBar = ui.copy_field(active.url, {
        open: active.url,
        primary: !outdated,
      });
      const outdatedNotice = outdated
        ? ui.notice(
            versionChanged
              ? `v${artifact.version} ready · published link is v${active.published_version}`
              : `Saved data changed · published link is v${active.published_version}`,
            { tone: "warn" },
          )
        : null;
      const unpublish = ui.button("Unpublish", "unpublish", {
        danger: true,
        confirm: "Take down this public link? Changes propagate within about a minute.",
      });
      if (isSignedOut(artifact)) {
        return ui.column(
          status,
          linkBar,
          outdatedNotice,
          ui.quiet("Sign in to change this link."),
          ui.buttons(canUnpublish(artifact, active) && unpublish, signIn),
        );
      }
      const about = { include_state: active.included_state };
      const isLegacy = active.manage_token !== undefined;
      const newLink = ui.button("New link", "publish", {
        about,
        confirm: "Replace this public link? The old one stops working within about a minute.",
        ...(isLegacy && outdated ? { primary: true } : { quiet: true }),
      });
      const update = outdated
        ? ui.button("Update link", "update", { about, primary: true })
        : ui.button("Extend 30 days", "update", { about });
      const footer = ui.buttons(unpublish, newLink, !isLegacy && update);
      return ui.column(status, linkBar, outdatedNotice, footer);
    }

    const aboutLink = ui.quiet(
      `Anyone with the secret link on ${host} can view a static snapshot for 30 days.`,
    );
    if (isSignedOut(artifact)) {
      return ui.column(
        aboutLink,
        ui.quiet("Sign in to publish. Your links are kept under your GitHub account."),
        ui.buttons(signIn),
      );
    }

    const includeState = typeof at?.include_state === "boolean" ? at.include_state : true;
    const state = await artifact.state();
    const hasState = isNonEmptyObject(state);
    const stateKb = hasState ? Math.max(1, Math.round(JSON.stringify(state).length / 1024)) : 0;
    const warnings = await detectLiveWarnings(artifact);

    return ui.column(
      aboutLink,
      warnings.length > 0 ? ui.notice(warnings.join(" "), { tone: "warn" }) : null,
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
        ui.button("Publish publicly", "publish", {
          about: { include_state: includeState },
          primary: true,
        }),
      ),
    );
  },

  actions: {
    async publish(artifact, about) {
      return oneAtATime(artifact, async () => {
        const includeState = includeStateFrom(about, true);
        const saved = await publishFresh(artifact, includeState, liveLink(artifact));
        return { copy: saved.url, toast: "Published and copied link" };
      });
    },

    async update(artifact, about) {
      return oneAtATime(artifact, async () => {
        const existing = liveLink(artifact);
        const includeState = includeStateFrom(about, readSaved(artifact)?.included_state ?? true);
        if (!existing) {
          const saved = await publishFresh(artifact, includeState);
          return { copy: saved.url, toast: "Published and copied link" };
        }
        const { saved, is_new } = await updateInPlace(artifact, existing, includeState);
        return is_new
          ? { copy: saved.url, toast: "Published a new link and copied it" }
          : { toast: `Updated public link to v${artifact.version}` };
      });
    },

    async unpublish(artifact) {
      return oneAtATime(artifact, async () => {
        const existing = readSaved(artifact);
        if (!existing) return { toast: "Already unpublished" };
        await deletePublication(artifact, existing);
        await artifact.save(undefined);
        return { toast: "Unpublished artifact" };
      });
    },
  },
};

function publishPrompt(artifact: Artifact, includeState: boolean): ToolPromptHint {
  const active = liveLink(artifact);
  if (active?.manage_token) {
    return {
      title: "Replace public link for {name}",
      text: "This link can’t be updated. You get a new one for 30 days, and the old one stops working within about a minute.",
      caution: `Everything in {version}’s files${includeState ? " and saved state" : ""} becomes public at the new link.`,
      button: "Replace public link",
      badge_icon: "refresh-cw",
      says: "Public Artifacts · Replaces existing link",
      doing: "Replacing public link for {name}…",
      done: "Replaced public link for {name} ({version})",
      facts: [
        {
          icon: "link",
          words: active.url.replace(/^https?:\/\//, ""),
          more: "Stops working",
          is_mono: true,
        },
      ],
    };
  }
  if (active) {
    return {
      title: "Update public link for {name}",
      text: "Replaces the live public copy in place and resets its 30-day expiry. If that link is gone, you get a new one.",
      caution: `Everything in {version}’s files${includeState ? " and saved state" : ""} immediately replaces the public version at this URL.`,
      button: "Update public link",
      badge_icon: "refresh-cw",
      says: "Public Artifacts · Updates existing link",
      doing: "Updating public link for {name}…",
      done: "Updated public link for {name} ({version})",
      facts: [
        {
          icon: "link",
          words: active.url.replace(/^https?:\/\//, ""),
          more: `Same link · now shows v${active.published_version}`,
          is_mono: true,
        },
      ],
    };
  }
  return {
    title: includeState ? "Publish {name} with state" : "Publish {name} publicly",
    text: includeState
      ? "Publishes this artifact and a snapshot of its saved state for 30 days."
      : "Anyone with the link can view this artifact for 30 days.",
    caution: includeState
      ? "Everything in the artifact’s files and its saved state becomes public. Live meh workspace queries won’t run on the public copy."
      : "Everything in this artifact’s files becomes public. Check for private data or hardcoded tokens before publishing.",
    button: includeState ? "Publish with state" : "Publish publicly",
    badge_icon: "globe",
    says: `Public Artifacts · {host}${includeState ? " · Includes saved state" : ""}`,
    doing: "Publishing {name}…",
    done: `Published {name} {version}${includeState ? " with saved state" : ""}`,
  };
}

type ToolArgs = {
  artifact_id?: string;
  include_state?: boolean;
};

function requireArtifact<T extends Artifact>(artifact: T | undefined): T {
  if (!artifact) throw new Error("An artifact context is required");
  return artifact;
}

function publishedResult(artifact: Artifact, saved: SavedPublication) {
  return {
    text: `Published "${artifact.name}" v${artifact.version} to ${saved.url} (expires ${formatDate(saved.expires_at_ms)}).`,
    data: {
      action: "published",
      url: saved.url,
      published_version: saved.published_version,
      included_state: saved.included_state,
      expires_at_ms: saved.expires_at_ms,
    },
  };
}

const tools = {
  async status(ctx: ToolContext) {
    const artifact = requireArtifact(ctx.artifact);
    const host = artifact.hosts[0] ?? "mehusercontent.com";
    const active = liveLink(artifact);
    if (!active) {
      return {
        text: `"${artifact.name}" (v${artifact.version}) is not currently published on ${host}.`,
        data: {
          published: false,
          host,
          artifact_id: artifact.id,
          current_version: artifact.version,
          current_state_rev: artifact.state_rev,
        },
      };
    }
    const outdated = isOutdated(artifact, active);
    const expires = formatDate(active.expires_at_ms);
    const statusLabel = outdated
      ? `outdated (published v${active.published_version}, current v${artifact.version})`
      : `up to date (v${active.published_version})`;
    return {
      text: `"${artifact.name}" is published at ${active.url} — ${statusLabel}, expires ${expires}.`,
      data: {
        published: true,
        outdated,
        host: active.host,
        url: active.url,
        published_version: active.published_version,
        published_state_rev: active.published_state_rev,
        current_version: artifact.version,
        current_state_rev: artifact.state_rev,
        included_state: active.included_state,
        published_at_ms: active.published_at_ms,
        expires_at_ms: active.expires_at_ms,
      },
    };
  },

  publish: {
    async describe(ctx: ReadOnlyToolContext, args: ToolArgs) {
      const artifact = requireArtifact(ctx.artifact);
      if (isSignedOut(artifact)) throw new Error(SIGN_IN_FIRST);
      const state = await artifact.state();
      const hasState = isNonEmptyObject(state);
      if (hasState && typeof args.include_state !== "boolean") {
        throw new Error(
          "This artifact has saved state. Pass include_state: true or include_state: false explicitly.",
        );
      }
      const includeState = typeof args.include_state === "boolean" ? args.include_state : false;
      return { ...publishPrompt(artifact, includeState), include_state: includeState };
    },

    async run(ctx: ToolContext, args: ToolArgs) {
      const artifact = requireArtifact(ctx.artifact);
      return oneAtATime(artifact, async () => {
        const state = await artifact.state();
        const hasState = isNonEmptyObject(state);
        if (hasState && typeof args.include_state !== "boolean") {
          throw new Error(
            "This artifact has saved state. Pass include_state: true or include_state: false explicitly.",
          );
        }
        const includeState = typeof args.include_state === "boolean" ? args.include_state : false;
        const active = liveLink(artifact);

        if (active) {
          const { saved: updated, is_new } = await updateInPlace(artifact, active, includeState);
          if (is_new) return publishedResult(artifact, updated);
          return {
            text: `Updated public link for "${artifact.name}" to v${artifact.version} at ${updated.url} (expires ${formatDate(updated.expires_at_ms)}).`,
            data: {
              action: "updated",
              url: updated.url,
              published_version: updated.published_version,
              included_state: updated.included_state,
              expires_at_ms: updated.expires_at_ms,
            },
          };
        }

        return publishedResult(artifact, await publishFresh(artifact, includeState));
      });
    },
  },

  async unpublish(ctx: ToolContext) {
    const artifact = requireArtifact(ctx.artifact);
    return oneAtATime(artifact, async () => {
      const existing = readSaved(artifact);
      if (!existing) {
        return {
          text: `"${artifact.name}" does not have an active public link.`,
          data: { unpublished: false, already_private: true },
        };
      }
      if (!canUnpublish(artifact, existing)) throw new Error(SIGN_IN_FIRST);
      await deletePublication(artifact, existing);
      await artifact.save(undefined);
      return {
        text: `Unpublished "${artifact.name}" (removed ${existing.url}; your artifact in meh is untouched).`,
        data: { unpublished: true, url: existing.url },
      };
    });
  },
};

export default extension({ artifact: artifactPanel, tools });
