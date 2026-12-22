import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { BusyTargetError, CARGO_TARGET_MARKERS, agentFolderRoots, formatGiB, isCargoTarget, lastUsedMs, listFolders, measureBlocks, openPaths, withIdleTarget } from "./build-folders-lib.mjs";
import { processAlive, writeWithoutFollowing } from "./free-space.mjs";

export const MIN_IDLE_HOURS = 3;
export const RECORD = ".ardia-reclaim.json";
const DEFAULT_IDLE_HOURS = 6;
const HOUR_MS = 3_600_000;
const ASIDE = /^\.reclaiming-(\d+)-(.+)$/;
const SLOT = /^agent-run-(cargo-(?:build|check)-\d{1,2})$/;
const here = path.dirname(fileURLToPath(import.meta.url));

export function idleHoursFrom(env = process.env, override = null) {
  const source = override === null ? "ARDIA_BUILD_FOLDER_IDLE_HOURS" : "--idle-hours";
  const text = String(override ?? env.ARDIA_BUILD_FOLDER_IDLE_HOURS ?? "").trim();
  if (text === "") return DEFAULT_IDLE_HOURS;
  if (Number(text) === 0 && override === null) return 0;
  if (!(Number(text) >= MIN_IDLE_HOURS)) throw new RangeError(`${source} takes ${MIN_IDLE_HOURS} hours or more, not ${JSON.stringify(text)}`);
  return Number(text);
}

export function setAsideWhenIdle({ from, to, usedBeforeMs }, { open = openPaths } = {}) {
  withIdleTarget(
    from,
    () => {
      if (!isCargoTarget(from)) throw new BusyTargetError("it isn't a cargo target");
      if (lastUsedMs(from) >= usedBeforeMs) throw new BusyTargetError("it was used after it was listed");
      const { dev, ino } = fs.lstatSync(from);
      writeWithoutFollowing(path.join(from, RECORD), JSON.stringify({ from, to, dev, ino }));
      fs.renameSync(from, to);
    },
    { open },
  );
}

function setAside(move, slot, open) {
  if (!slot) return setAsideWhenIdle(move, { open });
  const result = spawnSync(path.join(here, "locked"), [slot, "--wait", "0", "--", process.execPath, path.join(here, "build-folders"), "--set-aside", JSON.stringify(move)], { encoding: "utf8" });
  if (result.status !== 0) throw new BusyTargetError(result.status === 75 ? "its cargo slot is taken or it is in use" : `it couldn't be moved (${(result.stderr || "").trim()})`);
}

export function movedByReclaim(aside) {
  const name = ASIDE.exec(path.basename(aside))?.[2];
  try {
    const record = JSON.parse(fs.readFileSync(path.join(aside, RECORD), "utf8"));
    const { dev, ino } = fs.lstatSync(aside);
    return isCargoTarget(aside) && record.to === aside && record.from === path.join(path.dirname(aside), name) && record.dev === dev && record.ino === ino;
  } catch {
    return false;
  }
}

function leftovers(home, alive) {
  return agentFolderRoots(home).flatMap(({ dir }) => {
    const names = fs.existsSync(dir) ? fs.readdirSync(dir) : [];
    return names.filter((name) => ASIDE.test(name) && !alive(Number(ASIDE.exec(name)[1]))).map((name) => path.join(dir, name));
  });
}

function removeKeepingProofLast(aside) {
  const remove = (dir) => fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
  for (const name of fs.readdirSync(aside)) if (name !== RECORD && !CARGO_TARGET_MARKERS.includes(name)) remove(path.join(aside, name));
  remove(aside);
}

function putBack(aside) {
  const from = path.join(path.dirname(aside), ASIDE.exec(path.basename(aside))[2]);
  if (fs.existsSync(from)) return;
  fs.rmSync(path.join(aside, RECORD), { force: true });
  fs.renameSync(aside, from);
}

export function reclaimFolders({ home = os.homedir(), idleHours = DEFAULT_IDLE_HOURS, now = Date.now, open = openPaths, measure = measureBlocks, alive = processAlive, log = console.log } = {}) {
  const kept = [];
  const keep = (dir, why) => kept.push({ path: dir, why }) && log(`build-folders: kept ${dir}: ${why}`);
  const asides = [];
  for (const dir of leftovers(home, alive)) {
    if (movedByReclaim(dir)) asides.push(dir);
    else keep(dir, "nothing in it shows that a reclaim moved it here");
  }
  for (const folder of listFolders({ home, idleHours, now: now(), open: open() })) {
    if (folder.busy) continue;
    const to = path.join(path.dirname(folder.path), `.reclaiming-${process.pid}-${folder.name}`);
    try {
      setAside({ from: folder.path, to, usedBeforeMs: now() - idleHours * HOUR_MS }, SLOT.exec(folder.name)?.[1], open);
      asides.push(to);
    } catch (error) {
      keep(folder.path, error.message);
    }
  }
  const sizes = asides.length ? measure(asides) : null;
  const removed = [];
  for (const aside of asides) {
    try {
      withIdleTarget(aside, () => {
        if (!movedByReclaim(aside)) throw new BusyTargetError("nothing in it shows that a reclaim moved it here");
        removeKeepingProofLast(aside);
      }, { open });
      removed.push(path.join(path.dirname(aside), ASIDE.exec(path.basename(aside))[2]));
    } catch (error) {
      keep(aside, error.message);
      try {
        if (error instanceof BusyTargetError) putBack(aside);
      } catch (stuck) {
        keep(aside, `it couldn't be put back (${stuck.message})`);
      }
    }
  }
  if (removed.length) {
    const size = sizes && removed.length === asides.length ? `: ${formatGiB(sizes.together.unique)} freed (${formatGiB(sizes.together.allocated)} by du; the rest is shared with folders that stay)` : "";
    log(`build-folders: removed ${removed.length} idle build folder(s)${size}: ${removed.join(", ")}`);
  }
  return { removed, kept };
}
