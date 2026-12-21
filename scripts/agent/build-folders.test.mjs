import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withKernelLock } from "../lib/worktree-deps.mjs";
import { BusyTargetError, LAST_USED, idleHoursFrom, lastUsedMs, listFolders, markUsed, measureBlocks, openPaths, pruneStaleObjects, reclaimFolders, staleObjects, withIdleTarget } from "./build-folders-lib.mjs";

const cli = path.join(path.dirname(fileURLToPath(import.meta.url)), "build-folders");
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "build-folders-")));
test.after(() => fs.rmSync(root, { recursive: true, force: true }));
const onMac = process.platform === "darwin";
const HOUR = 3_600_000;
let serial = 0;
const fresh = () => path.join(root, `home-${serial++}`);
const write = (file, text = "x") => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
};
const quiet = () => {};

function folder(home, name) {
  const dir = path.join(home, name);
  write(path.join(dir, "CACHEDIR.TAG"));
  write(path.join(dir, "debug", "build", "ui", "out"), "y".repeat(64 * 1024));
  return dir;
}
const later = (hours) => () => Date.now() + hours * HOUR;
const reclaim = (home, options = {}) => reclaimFolders({ home, now: later(7), open: () => [], log: quiet, ...options });

test("only idle agent build folders go; warm snapshots, other folders and links stay", () => {
  const home = fresh();
  const remote = folder(home, "ardia-remote/target/wt");
  const kept = [folder(home, "ardia/target/warm-main"), folder(home, "ardia/target/debug"), folder(home, "elsewhere")];
  write(path.join(home, "ardia-remote", "target", "notes", "plan.md"));
  fs.symlinkSync(kept[2], path.join(home, "ardia-remote", "target", "link"));
  assert.deepEqual(reclaim(home, { dryRun: true }).removed, []);
  assert.equal(fs.existsSync(remote), true);
  assert.deepEqual(reclaim(home).removed, [remote]);
  assert.equal(fs.existsSync(remote), false);
  for (const dir of [...kept, path.join(home, "ardia-remote", "target", "notes", "plan.md"), path.join(home, "ardia-remote", "target", "link")]) assert.equal(fs.existsSync(dir), true, dir);
});

test("a folder used within the limit, held open, or that lsof can't vouch for stays", () => {
  const home = fresh();
  const dir = folder(home, "ardia-remote/target/wt");
  assert.match(reclaim(home, { now: later(5) }).folders[0].keep, /used in the last 6 h/);
  assert.match(reclaim(home, { open: () => [path.join(dir, "debug", "ui-test")] }).folders[0].keep, /holds it open/);
  assert.match(reclaim(home, { open: () => null }).folders[0].keep, /can't tell/);
  assert.equal(fs.existsSync(path.join(dir, "CACHEDIR.TAG")), true);
});

test("a process that opens the folder after the first check gets it back untouched", () => {
  const home = fresh();
  const dir = folder(home, "ardia-remote/target/wt");
  let calls = 0;
  const open = () => (calls++ < 2 ? [] : fs.readdirSync(path.dirname(dir)).map((name) => path.join(path.dirname(dir), name, "debug", "lib.rlib")));
  assert.deepEqual(reclaim(home, { open }).removed, []);
  assert.equal(calls, 3);
  assert.deepEqual(fs.readdirSync(path.dirname(dir)), ["wt"]);
  assert.equal(fs.existsSync(path.join(dir, "CACHEDIR.TAG")), true);
});

test("what a killed reclaim set aside goes next time, unless that reclaim still runs", () => {
  const home = fresh();
  const left = folder(home, "ardia-remote/target/.reclaiming-999991-wt");
  reclaim(home, { alive: () => true });
  assert.equal(fs.existsSync(left), true);
  reclaim(home, { alive: () => false });
  assert.equal(fs.existsSync(left), false);
});

test("a write to an old folder's marker or a crate's incremental folder counts as use", () => {
  const dir = folder(fresh(), "ardia-remote/target/wt");
  write(path.join(dir, "debug", "incremental", "ui-1", "s-1", "dep"));
  markUsed(dir);
  const usedAt = (touched, field) => lastUsedMs(dir, { statOf: (file) => ({ mtimeMs: 1, ctimeMs: 1, birthtimeMs: 1, isDirectory: () => fs.statSync(file).isDirectory(), ...(file === touched && { [field]: 9 }) }) });
  assert.equal(usedAt(null), 1);
  for (const field of ["mtimeMs", "ctimeMs", "birthtimeMs"]) assert.equal(usedAt(path.join(dir, "debug", "incremental", "ui-1"), field), 9);
  assert.equal(usedAt(path.join(dir, LAST_USED), "mtimeMs"), 9);
});

test("a short build that starts and ends after the listing keeps the folder", () => {
  const home = fresh();
  const dir = folder(home, "ardia-remote/target/wt");
  let calls = 0;
  const open = () => {
    if (++calls === 2) markUsed(dir);
    return [];
  };
  const result = reclaim(home, { open, now: () => Date.now() + (calls < 2 ? 7 : 0) * HOUR });
  assert.deepEqual(result.removed, []);
  assert.match(result.folders[0].keep, /used in the last 6 h/);
  assert.equal(fs.existsSync(path.join(dir, "CACHEDIR.TAG")), true);
});

test("the idle limit is 6 h, never under 3, and 0 in the environment turns the sweep off", () => {
  assert.equal(idleHoursFrom({}), 6);
  assert.equal(idleHoursFrom({ ARDIA_BUILD_FOLDER_IDLE_HOURS: "0" }), 0);
  assert.equal(idleHoursFrom({}, "12"), 12);
  for (const hours of ["0", "1", "soon"]) assert.throws(() => idleHoursFrom({}, hours), RangeError);
  assert.equal(spawnSync(process.execPath, [cli, "--reclaim", "--idle-hours", "1"], { env: { ...process.env, HOME: fresh() } }).status, 64);
});

test("lsof sees this process's open files", { skip: spawnSync("lsof", ["-v"]).error && "needs lsof" }, () => {
  const file = path.join(fresh(), "held");
  write(file);
  const fd = fs.openSync(file, "r");
  assert.ok(openPaths().includes(file));
  fs.closeSync(fd);
});

const unit = "ui-0123456789abcdef";
const object = (generation, part = "a") => `${unit}.${part}.${generation}.rcgu.o`;

test("pruning keeps the objects the artifact names, whatever their age, and everything when no artifact says", () => {
  const out = path.join(fresh(), "debug", "build", "ui", "h", "out");
  for (const generation of ["g1", "g2", "g3"]) for (const part of ["a", "b"]) write(path.join(out, object(generation, part)));
  fs.utimesSync(path.join(out, object("g2")), 1, 1);
  assert.deepEqual(staleObjects(out), [], "nothing says which set is current");
  write(path.join(out, unit), Buffer.concat([Buffer.alloc(8 * 1024 * 1024 - 20), Buffer.from(`/t/${object("g2")}\0/t/${object("g2", "b")}\0`)]));
  write(path.join(out, "other-0123456789abcdef.a.g1.rcgu.o"));
  assert.equal(pruneStaleObjects(out, { measure: () => null }).files, 4);
  assert.deepEqual(fs.readdirSync(out).sort(), ["other-0123456789abcdef.a.g1.rcgu.o", unit, object("g2"), object("g2", "b")].sort());
});

test("unique blocks leave out what a clone or a hard link elsewhere still holds", { skip: !onMac && "APFS clones need macOS" }, () => {
  const home = fresh();
  const size = 1024 * 1024;
  const one = path.join(home, "one");
  write(path.join(one, "lib"), "z".repeat(size));
  spawnSync("cp", ["-cR", one, path.join(home, "two")]);
  write(path.join(one, "own"), "q".repeat(size));
  fs.linkSync(path.join(one, "own"), path.join(home, "outside"));
  const measured = measureBlocks([one, path.join(home, "two")]);
  if (!measured) return;
  assert.deepEqual(measured.roots.map((entry) => entry.unique), [0, 0]);
  assert.equal(measured.roots[0].allocated, 2 * size);
  assert.equal(measured.together.unique, size, "both clones together free the shared megabyte once");
});

test("the listing names each folder and deletes nothing", () => {
  const home = fresh();
  const dir = folder(home, "ardia-remote/target/wt");
  const shown = spawnSync(process.execPath, [cli], { env: { ...process.env, HOME: home }, encoding: "utf8" });
  assert.equal(shown.status, 0, shown.stderr);
  assert.match(shown.stdout, /ardia-remote\/target\/wt \(kept: used in the last 6 h\)\n0 idle folder/);
  assert.equal(listFolders({ home }).length, 1);
  assert.equal(fs.existsSync(dir), true);
});

test("nothing is deleted while cargo holds the folder's lock, and no build can take it during the delete", { skip: !onMac && "needs lsof and flock" }, () => {
  const home = fresh();
  const dir = folder(home, "ardia-remote/target/wt");
  const lock = path.join(dir, "debug", ".cargo-lock");
  write(lock, "");
  const locked = (file) => spawnSync("perl", ["-e", 'use Fcntl ":flock"; open(my $f, "<", $ARGV[0]) or exit 2; exit(flock($f, LOCK_EX | LOCK_NB) ? 0 : 1)', file]).status === 1;
  withKernelLock(lock, () => {
    assert.throws(() => withIdleTarget(dir, () => assert.fail("ran")), BusyTargetError);
    assert.match(reclaim(home).folders[0].keep, /a cargo build holds it/);
    assert.equal(spawnSync(process.execPath, [cli, "--prune", dir]).status, 75);
  });
  assert.equal(fs.existsSync(dir), true);
  assert.equal(withIdleTarget(dir, () => locked(lock)), true, "the lock is held while the action runs, and its own holder doesn't count as use");
  assert.throws(() => withIdleTarget(dir, () => assert.fail("ran"), { open: () => [path.join(dir, "debug", "ui-test")] }), /holds it open/);
});
