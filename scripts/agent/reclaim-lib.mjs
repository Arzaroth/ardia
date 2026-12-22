import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { BusyTargetError, agentFolderRoots, formatGiB, holdsOrSitsIn, holdsOrSitsInPublished, isCargoTarget, lastUsedMs, listFolders, measureBlocks, openPaths, withIdleTarget } from "./build-folders-lib.mjs";
import { processAlive, writeWithoutFollowing } from "./free-space.mjs";
import { snapshotRoots } from "./warm-main-lib.mjs";

export const MIN_IDLE_HOURS = 3;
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

export const recordOf = (aside) => `${aside}.json`;

export function setAsideWhenIdle({ from, to, usedBeforeMs }, { open = openPaths } = {}) {
  withIdleTarget(
    from,
    () => {
      if (!isCargoTarget(from)) throw new BusyTargetError("it isn't a cargo target");
      if (holdsOrSitsInPublished(from)) throw new BusyTargetError("it holds or sits in a published warm snapshot");
      if (lastUsedMs(from) >= usedBeforeMs) throw new BusyTargetError("it was used after it was listed");
      const { dev, ino } = fs.lstatSync(from);
      writeWithoutFollowing(recordOf(to), JSON.stringify({ from, to, dev, ino }));
      try {
        fs.renameSync(from, to);
      } catch (error) {
        fs.rmSync(recordOf(to), { force: true });
        throw error;
      }
    },
    { open },
  );
}

function setAside(move, slot, open) {
  if (!slot) return setAsideWhenIdle(move, { open });
  const result = spawnSync(path.join(here, "locked"), [slot, "--wait", "0", "--", process.execPath, path.join(here, "build-folders"), "--set-aside", JSON.stringify(move)], { encoding: "utf8" });
  if (result.status !== 0) throw new BusyTargetError(result.status === 75 ? "its cargo slot is taken or it is in use" : `it couldn't be moved (${(result.stderr || "").trim()})`);
}

const originalOf = (aside) => path.join(path.dirname(aside), ASIDE.exec(path.basename(aside))[2]);

function recordFor(aside) {
  try {
    const record = JSON.parse(fs.readFileSync(recordOf(aside), "utf8"));
    return record.to === aside && record.from === originalOf(aside) ? record : null;
  } catch {
    return null;
  }
}

export function movedByReclaim(aside) {
  const record = recordFor(aside);
  const stat = fs.lstatSync(aside, { throwIfNoEntry: false });
  return Boolean(record && stat && record.dev === stat.dev && record.ino === stat.ino);
}

function leftovers(home, alive, log) {
  const found = [];
  for (const { dir } of agentFolderRoots(home)) {
    let entries = [];
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch (error) {
      if (error.code !== "ENOENT") log(`build-folders: skipped ${dir}: ${error.message}`);
    }
    for (const entry of entries) {
      const file = path.join(dir, entry.name);
      const pid = Number(ASIDE.exec(entry.name)?.[1]);
      if (!pid || alive(pid)) continue;
      if (entry.isDirectory()) found.push(file);
      const aside = file.slice(0, -".json".length);
      try {
        if (recordOf(aside) === file && !fs.existsSync(aside) && recordFor(aside)) fs.rmSync(file, { force: true });
      } catch (error) {
        log(`build-folders: skipped ${file}: ${error.message}`);
      }
    }
  }
  return found;
}

export function reclaimFolders({ home = os.homedir(), env = process.env, idleHours = DEFAULT_IDLE_HOURS, now = Date.now, open = openPaths, measure = measureBlocks, alive = processAlive, log = console.log } = {}) {
  const kept = [];
  const keep = (dir, why) => kept.push({ path: dir, why }) && log(`build-folders: kept ${dir}: ${why}`);
  const asides = [];
  const snapshots = snapshotRoots(env, home);
  for (const dir of leftovers(home, alive, log)) {
    try {
      if (snapshots.some((snapshot) => holdsOrSitsIn(dir, snapshot)) || holdsOrSitsInPublished(dir)) keep(dir, "it holds or sits in the warm snapshots");
      else if (movedByReclaim(dir)) asides.push(dir);
      else keep(dir, "no record shows that a reclaim moved it here");
    } catch (error) {
      keep(dir, error.message);
    }
  }
  for (const folder of listFolders({ home, env, idleHours, now: now(), open: open(), log })) {
    if (folder.published) keep(folder.path, folder.busy);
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
        if (!movedByReclaim(aside)) throw new BusyTargetError("no record shows that a reclaim moved it here");
        fs.rmSync(aside, { recursive: true, force: true, maxRetries: 3 });
      }, { open });
      fs.rmSync(recordOf(aside), { force: true });
      removed.push(originalOf(aside));
    } catch (error) {
      keep(aside, `${error.message}; the next reclaim finishes it`);
    }
  }
  if (removed.length) {
    const size = sizes && removed.length === asides.length ? `: ${formatGiB(sizes.together.unique)} freed (${formatGiB(sizes.together.allocated)} by du; the rest is shared with folders that stay)` : "";
    log(`build-folders: removed ${removed.length} idle build folder(s)${size}: ${removed.join(", ")}`);
  }
  return { removed, kept };
}
