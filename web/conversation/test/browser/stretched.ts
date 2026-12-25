import type { Scene } from "../../dev/scenes.ts";

const LONG = "crates/meh_authentication_service/src/refresh_tokens/SingleFlightRefreshCoordinator.generated.test.tsx";
const LONG_NAME = "the-old-laptop-in-the-office";
const WRITTEN = new Set(["title", "text", "question", "answer", "choices", "subject", "summary", "note", "why", "helper", "path", "asks", "trouble", "more", "waits", "waits_for", "not_sent"]);
const NOT_WORDS = new Set(["data", "html", "result", "id", "thread"]);

const longer = (key: string, its: unknown) => (key === "device" && typeof its === "string" ? LONG_NAME : stretch(its, WRITTEN.has(key)));

function stretch(value: unknown, isWords: boolean): unknown {
  if (typeof value === "string") return isWords && value ? `${value} ${LONG}` : value;
  if (Array.isArray(value)) return value.map((one) => stretch(one, isWords));
  if (typeof value !== "object" || value === null) return value;
  return Object.fromEntries(Object.entries(value).map(([key, its]) => [key, NOT_WORDS.has(key) && typeof its !== "string" ? its : longer(key, its)]));
}

export function stretched(scene: Scene) {
  const { events, summary, made, held, subthreads } = scene;
  const keepsWho = (event: Scene["events"][number]) => ("device" in event ? { device: event.device } : {});
  scene.events = events.map((event) => ({ ...(stretch(event, false) as typeof event), ...keepsWho(event) }) as typeof event);
  scene.summary = stretch(summary, false) as typeof summary;
  if (made) scene.made = stretch(made, false) as typeof made;
  if (held) scene.held = stretch(held, false) as typeof held;
  if (subthreads) scene.subthreads = stretch(subthreads, false) as typeof subthreads;
}
