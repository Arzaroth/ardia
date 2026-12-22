import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { LockUnavailableError, withKernelLock } from "../lib/worktree-deps.mjs";
import { writeWithoutFollowing } from "./free-space.mjs";
import { snapshotRoots } from "./warm-main-lib.mjs";

export const DEFAULT_IDLE_HOURS = 6;
const HOUR_MS = 3_600_000;
const GIB = 1024 ** 3;
const here = path.dirname(fileURLToPath(import.meta.url));
const UNIQUE_BLOCKS = path.join(here, "..", "lib", "unique-blocks.py");
const OBJECT = /^(.+-[0-9a-f]{16})\..+\.([0-9a-z]+)\.rcgu\.o$/;
const OBJECT_SUFFIX = Buffer.from(".rcgu.o");
const SKIPPED = new Set(["incremental", ".fingerprint"]);
const CHUNK = 8 * 1024 * 1024;
const NAME_TAIL = 512;

export const formatGiB = (bytes) => `${(bytes / GIB).toFixed(1)} GiB`;

function lstatOrNull(file) {
  try {
    return fs.lstatSync(file);
  } catch {
    return null;
  }
}

function entriesOf(dir) {
  try {
    return fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return [];
  }
}

export function usablePython() {
  const found = spawnSync("/bin/sh", ["-c", "command -v python3"], { encoding: "utf8" });
  const python = found.status === 0 ? found.stdout.trim() : "";
  if (!python) return null;
  if (python === "/usr/bin/python3" && spawnSync("xcode-select", ["-p"], { stdio: "ignore" }).status !== 0) return null;
  return python;
}

export function measureBlocks(paths, { filesFrom = null } = {}) {
  const python = process.platform === "darwin" ? usablePython() : null;
  if (!python) return null;
  const args = filesFrom ? ["--files-from-stdin"] : paths;
  const result = spawnSync(python, ["-I", UNIQUE_BLOCKS, ...args], { encoding: "utf8", input: filesFrom ? filesFrom.join("\0") : undefined, maxBuffer: 64 * 1024 * 1024 });
  if (result.error || result.status !== 0) return null;
  return JSON.parse(result.stdout);
}

function generationsNamedIn(file, unit) {
  const named = new Set();
  const prefix = Buffer.from(`${unit}.`);
  const fd = fs.openSync(file, "r");
  try {
    const buffer = Buffer.alloc(CHUNK + NAME_TAIL);
    let kept = 0;
    for (;;) {
      const read = fs.readSync(fd, buffer, kept, CHUNK, null);
      if (read === 0) return named;
      const filled = kept + read;
      const view = buffer.subarray(0, filled);
      for (let at = view.indexOf(OBJECT_SUFFIX); at >= 0; at = view.indexOf(OBJECT_SUFFIX, at + 1)) {
        const window = view.subarray(Math.max(0, at - NAME_TAIL), at);
        const start = window.lastIndexOf(prefix);
        if (start < 0) continue;
        const generation = /^[^\0/]*\.([0-9a-z]+)$/.exec(window.subarray(start + prefix.length - 1).toString("latin1"));
        if (generation) named.add(generation[1]);
      }
      kept = Math.min(NAME_TAIL, filled);
      buffer.copyWithin(0, filled - kept, filled);
    }
  } finally {
    fs.closeSync(fd);
  }
}

function staleObjectsIn(dir, names) {
  const units = new Map();
  for (const name of names) {
    const match = OBJECT.exec(name);
    if (!match) continue;
    const generations = units.get(match[1]) ?? new Map();
    generations.set(match[2], [...(generations.get(match[2]) ?? []), name]);
    units.set(match[1], generations);
  }
  const stale = [];
  for (const [unit, generations] of units) {
    if (generations.size < 2) continue;
    const artifacts = names.filter((name) => [unit, `lib${unit}.rlib`, `lib${unit}.dylib`, `lib${unit}.a`].includes(name));
    const current = new Set(artifacts.flatMap((name) => [...generationsNamedIn(path.join(dir, name), unit)]));
    if (![...generations.keys()].some((generation) => current.has(generation))) continue;
    for (const [generation, files] of generations) if (!current.has(generation)) stale.push(...files.map((name) => path.join(dir, name)));
  }
  return stale;
}

export function staleObjects(target) {
  const stale = [];
  const visit = (dir) => {
    const names = [];
    for (const entry of entriesOf(dir)) {
      if (entry.isDirectory()) {
        if (!SKIPPED.has(entry.name)) visit(path.join(dir, entry.name));
      } else if (entry.isFile()) names.push(entry.name);
    }
    stale.push(...staleObjectsIn(dir, names));
  };
  visit(target);
  return stale;
}

export function pruneStaleObjects(target, { measure = measureBlocks } = {}) {
  const files = staleObjects(target);
  if (!files.length) return { files: 0, allocated: 0, unique: 0 };
  const sizes = measure([], { filesFrom: files })?.together ?? { allocated: null, unique: null };
  for (const file of files) fs.rmSync(file, { force: true });
  return { files: files.length, allocated: sizes.allocated, unique: sizes.unique };
}

export function describePrune(result, target) {
  const size = result.unique === null ? "" : `, ${formatGiB(result.unique)} of it in no other folder (${formatGiB(result.allocated)} by du)`;
  return `removed ${result.files} debug objects that earlier builds left in ${target}${size}`;
}

export function agentFolderRoots(home = os.homedir()) {
  return [
    { dir: path.join(home, "ardia", "target"), accepts: (name) => /^agent-run-[\w.-]+$/.test(name) },
    { dir: path.join(home, "ardia-remote", "target"), accepts: (name) => !name.startsWith(".") },
  ];
}

export function isCargoTarget(dir) {
  return ["CACHEDIR.TAG", ".rustc_info.json", ".warm-main.json"].some((name) => lstatOrNull(path.join(dir, name)));
}

export function lastUsedMs(dir, { statOf = lstatOrNull } = {}) {
  let newest = 0;
  const visit = (file, depth) => {
    const stat = statOf(file);
    if (!stat) return;
    newest = Math.max(newest, stat.mtimeMs, stat.ctimeMs, stat.birthtimeMs);
    if (stat.isDirectory() && depth < 3) for (const entry of entriesOf(file)) visit(path.join(file, entry.name), depth + 1);
  };
  visit(dir, 0);
  return newest;
}

export function openPaths() {
  const result = spawnSync("lsof", ["-w", "-n", "-P", "-FpRn"], { encoding: "utf8", maxBuffer: 512 * 1024 * 1024 });
  if (result.error || !result.stdout.includes(`\np${process.pid}\n`)) return null;
  const files = [];
  let ownLockHolder = false;
  for (const line of result.stdout.split("\n")) {
    if (line.startsWith("p")) ownLockHolder = false;
    else if (line.startsWith("R")) ownLockHolder = line === `R${process.pid}`;
    else if (line.startsWith("n/") && !ownLockHolder) files.push(line.slice(1));
  }
  return files;
}

export class BusyTargetError extends Error {}

const CARGO_LOCKS = new Set([".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"]);

function cargoLocks(target) {
  const locks = [];
  const visit = (dir, depth) => {
    for (const entry of entriesOf(dir)) {
      if (entry.isFile() && CARGO_LOCKS.has(entry.name)) locks.push(path.join(dir, entry.name));
      else if (entry.isDirectory() && depth < 2) visit(path.join(dir, entry.name), depth + 1);
    }
  };
  visit(target, 0);
  return locks.sort();
}

export function withIdleTarget(target, action, { open = openPaths } = {}) {
  const real = fs.realpathSync(target);
  const take = ([lock, ...rest]) => {
    if (lock) return withKernelLock(lock, () => take(rest), { waitSeconds: 0 });
    const files = open();
    if (!files) throw new BusyTargetError("lsof can't tell whether a process holds it open");
    if (holds(files, real)) throw new BusyTargetError("a process holds it open");
    return action(real);
  };
  try {
    return take(cargoLocks(real));
  } catch (error) {
    if (error instanceof LockUnavailableError) throw new BusyTargetError(`its cargo lock can't be taken (${error.message})`);
    throw error;
  }
}

const holds = (open, dir) => open.some((file) => file === dir || file.startsWith(`${dir}/`));

function identityOf(file) {
  try {
    const { dev, ino } = fs.statSync(file);
    return `${dev}:${ino}`;
  } catch {
    return null;
  }
}

function identitiesUpFrom(file) {
  let at = path.resolve(file);
  while (at !== path.dirname(at) && !identityOf(at)) at = path.dirname(at);
  const found = new Set();
  for (at = fs.realpathSync(at); ; at = path.dirname(at)) {
    found.add(identityOf(at));
    if (at === path.dirname(at)) return found;
  }
}

export function holdsOrSitsIn(dir, root) {
  const [own, other] = [identityOf(dir), identityOf(root)];
  return own === null || identitiesUpFrom(root).has(own) || (other !== null && identitiesUpFrom(dir).has(other));
}

const PUBLISHED = ".warm-main-published.json";
const present = (file) => Boolean(fs.lstatSync(file, { throwIfNoEntry: false }));

export function markPublished(dir, as = dir) {
  const file = path.join(dir, PUBLISHED);
  const text = JSON.stringify({ path: path.join(fs.realpathSync(path.dirname(as)), path.basename(as)) });
  if (!present(file) || fs.readFileSync(file, "utf8") !== text) writeWithoutFollowing(file, text);
}

function isPublished(dir) {
  const file = path.join(dir, PUBLISHED);
  if (!present(file)) return false;
  let original = null;
  try {
    original = JSON.parse(fs.readFileSync(file, "utf8")).path;
  } catch {
    return true;
  }
  const there = typeof original === "string" ? identityOf(original) : null;
  const isCopy = there !== null && there !== identityOf(dir) && present(path.join(original, PUBLISHED));
  return !isCopy;
}

export function holdsOrSitsInPublished(dir) {
  const real = fs.realpathSync(dir);
  for (let at = real; at !== path.dirname(at); ) {
    at = path.dirname(at);
    if (isPublished(at)) return true;
  }
  const holdsOne = (folder) => isPublished(folder) || fs.readdirSync(folder, { withFileTypes: true }).some((entry) => entry.isDirectory() && holdsOne(path.join(folder, entry.name)));
  return holdsOne(real);
}

export function listFolders({ home = os.homedir(), env = process.env, idleHours = DEFAULT_IDLE_HOURS, now = Date.now(), open = openPaths(), log = console.error } = {}) {
  const folders = [];
  const snapshots = snapshotRoots(env, home);
  for (const root of agentFolderRoots(home)) {
    for (const entry of entriesOf(root.dir)) {
      const dir = path.join(root.dir, entry.name);
      if (!entry.isDirectory() || !root.accepts(entry.name) || !isCargoTarget(dir)) continue;
      try {
        const real = fs.realpathSync(dir);
        if (snapshots.some((snapshot) => holdsOrSitsIn(dir, snapshot))) continue;
        const idleMs = Math.max(0, now - lastUsedMs(dir));
        let busy = null;
        if (idleMs < idleHours * HOUR_MS) busy = `used in the last ${idleHours} h`;
        else if (!open) busy = "lsof can't tell whether a process holds it open";
        else if (holds(open, real) || holds(open, dir)) busy = "a process holds it open";
        const published = !busy && holdsOrSitsInPublished(dir);
        if (published) busy = "it holds or sits in a published warm snapshot";
        folders.push({ path: dir, name: entry.name, idleMs, busy, published });
      } catch (error) {
        log(`build-folders: skipped ${dir}: ${error.message}`);
      }
    }
  }
  return folders;
}
