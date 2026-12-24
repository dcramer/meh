import { execFile } from "node:child_process";
import { accessSync, constants, existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { userInfo } from "node:os";
import { delimiter, join } from "node:path";
import { promisify } from "node:util";

const CARDS = "/dev/dri";
const GROUPS = "/etc/group";
const MAKERS_OF_CARDS = ["0x1002", "0x10de", "0x8086"];
const LETS_IN_WITHIN_MS = 5_000;

const isACard = (name) => {
  const maker = `/sys/class/drm/${name}/device/vendor`;
  return name.startsWith("renderD") && existsSync(maker) && MAKERS_OF_CARDS.includes(readFileSync(maker, "utf8").trim());
};
const cardsHere = () => (process.platform === "linux" && existsSync(CARDS) ? readdirSync(CARDS).filter(isACard).map((name) => join(CARDS, name)) : []);
export const cards = process.env.MEH_BLENDER_CARDS?.split(delimiter).filter(Boolean) ?? cardsHere();

export const isLocked = (card) => {
  try {
    accessSync(card, constants.R_OK | constants.W_OK);
    return false;
  } catch {
    return true;
  }
};

const quoted = (word) => `'${word.replaceAll("'", `'\\''`)}'`;
const inGroup = (group, command) => ["sg", group, "-c", `exec ${command.map(quoted).join(" ")}`];
const findsAWayIn = async (all, known) => {
  if (!all.length || !all.every(isLocked)) return undefined;
  const [card] = all;
  const user = userInfo();
  const groups = readFileSync(known, "utf8").split("\n").map((line) => line.split(":"));
  const withId = (id) => groups.find((its) => its[2] === `${id}`);
  const [its, own] = [withId(statSync(card).gid), withId(user.gid)];
  if (!own || !its?.[3].split(",").includes(user.username)) return undefined;
  const letsIn = (command) => inGroup(its[0], inGroup(own[0], command));
  const [program, ...args] = letsIn(["test", "-r", card, "-a", "-w", card]);
  await promisify(execFile)(program, args, { timeout: LETS_IN_WITHIN_MS });
  return letsIn;
};
export const wayIn = (all = cards, known = GROUPS) => findsAWayIn(all, known).catch(() => undefined);

const childrenOf = (pid) => {
  try {
    return readFileSync(`/proc/${pid}/task/${pid}/children`, "utf8").split(" ").filter(Boolean).map(Number);
  } catch {
    return [];
  }
};
const startedBy = (pid) => {
  const all = childrenOf(pid);
  return [...all, ...all.flatMap(startedBy)];
};
export const kills = (its) => {
  const inside = startedBy(its.pid);
  its.kill("SIGKILL");
  for (const pid of inside) {
    try {
      process.kill(pid, "SIGKILL");
    } catch {}
  }
};
