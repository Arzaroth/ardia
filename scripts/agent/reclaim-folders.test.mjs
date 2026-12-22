import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withKernelLock } from "../lib/worktree-deps.mjs";
import { markPublished } from "./build-folders-lib.mjs";
import { idleHoursFrom, movedByReclaim, reclaimFolders, recordOf, setAsideWhenIdle } from "./reclaim-lib.mjs";
import { launchdPlist } from "./warm-main-lib.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "reclaim-")));
test.after(() => fs.rmSync(root, { recursive: true, force: true }));
process.env.AC_LOCK_ROOT = path.join(root, "locks");
fs.mkdirSync(process.env.AC_LOCK_ROOT);
const skip = process.platform !== "darwin" && "needs lsof and lockf";
const HOUR = 3_600_000;
const later = () => Date.now() + 7 * HOUR;
let serial = 0;
const fresh = () => path.join(root, `home-${serial++}`);
const write = (file, text = "x") => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
};
const remote = (home, name = "wt") => path.join(home, "ardia-remote", "target", name);
const slotFolder = (home) => path.join(home, "ardia", "target", "agent-run-cargo-build-1");
function cargoTarget(dir) {
  write(path.join(dir, "CACHEDIR.TAG"));
  write(path.join(dir, "debug", ".cargo-lock"), "");
  write(path.join(dir, "debug", "build", "ui", "out"));
  return dir;
}
const reclaim = (home, options = {}) => reclaimFolders({ home, now: later, open: () => [], log: () => {}, ...options });
const exists = (dir) => fs.existsSync(dir);

test("an idle cargo target goes, from a slot or a remote copy; everything else beside it stays", { skip }, () => {
  const home = fresh();
  const idle = [cargoTarget(remote(home)), cargoTarget(slotFolder(home))];
  const kept = [cargoTarget(path.join(home, "ardia", "target", "warm-main")), remote(home, "notes")];
  write(path.join(kept[1], "plan.md"));
  assert.deepEqual(reclaim(home, { now: Date.now }).removed, [], "used within the limit");
  assert.deepEqual(reclaim(home).removed.sort(), idle.sort());
  assert.deepEqual([...idle, ...kept].map(exists), [false, false, true, true]);
});

test("a folder named like a leftover is kept and named unless a record shows that a reclaim moved that very folder", { skip }, () => {
  const home = fresh();
  const aside = remote(home, ".reclaiming-999991-wt");
  const refused = (why) => {
    const lines = [];
    const result = reclaim(home, { alive: () => false, log: (line) => lines.push(line) });
    assert.deepEqual([result.removed, exists(aside)], [[], true], why);
    assert.match(lines.join("\n"), /kept .+\.reclaiming-999991-wt: no record shows that a reclaim moved it here/, why);
  };
  write(path.join(aside, "thesis.md"));
  refused("no record");
  cargoTarget(aside);
  refused("a cargo target without a record");
  const { dev, ino } = fs.lstatSync(aside);
  const record = { from: remote(home), to: aside, dev, ino };
  for (const [why, wrong] of [["another source", { from: remote(home, "other") }], ["another destination", { to: remote(home) }], ["a copy", { ino: ino + 1 }]]) {
    write(recordOf(aside), JSON.stringify({ ...record, ...wrong }));
    refused(why);
  }
  const notes = remote(home, ".reclaiming-999991-notes.json");
  write(notes, "{}");
  refused("someone else's json");
  assert.equal(exists(notes), true);
});

test("what a killed reclaim really moved goes next time, but not while that reclaim runs", { skip }, () => {
  const home = fresh();
  const aside = remote(home, ".reclaiming-999991-wt");
  setAsideWhenIdle({ from: cargoTarget(remote(home)), to: aside, usedBeforeMs: later() }, { open: () => [] });
  assert.equal(movedByReclaim(aside), true);
  assert.deepEqual([reclaim(home, { alive: () => true }).removed, exists(aside)], [[], true]);
  assert.deepEqual([reclaim(home, { alive: () => false }).removed, exists(aside)], [[remote(home)], false]);
});

test("a build that finishes after the listing keeps its folder, whether or not a slot guards it", { skip }, () => {
  for (const place of [remote, slotFolder]) {
    const home = fresh();
    const dir = cargoTarget(place(home));
    let listed = false;
    const now = () => {
      if (listed) {
        write(path.join(dir, ".ardia-last-used"), "");
        fs.utimesSync(path.join(dir, ".ardia-last-used"), new Date(later()), new Date(later()));
      }
      listed = true;
      return later();
    };
    const result = reclaim(home, { now });
    assert.equal(result.kept.length, 1, "it was listed as idle and refused at the move");
    assert.deepEqual([result.removed, exists(dir), fs.readdirSync(path.dirname(dir)).filter((name) => name.startsWith(".reclaiming-")).length], [[], true, 0]);
  }
});

test("a taken slot, a held cargo lock and a lock that can't be opened each keep one folder and let the rest go", { skip: skip || (process.getuid() === 0 && "root can't be refused") }, () => {
  const home = fresh();
  const [held, refused, free] = ["held", "refused", "free"].map((name) => cargoTarget(remote(home, name)));
  const slot = cargoTarget(slotFolder(home));
  fs.chmodSync(path.join(refused, "debug", ".cargo-lock"), 0o400);
  const ready = path.join(home, "ready");
  const script = `import { reclaimFolders } from ${JSON.stringify(path.join(here, "reclaim-lib.mjs"))}; console.log(JSON.stringify(reclaimFolders({ home: ${JSON.stringify(home)}, now: () => Date.now() + ${7 * HOUR}, open: () => [], log: () => {} })));`;
  write(ready, script);
  const run = withKernelLock(path.join(held, "debug", ".cargo-lock"), () =>
    spawnSync(path.join(here, "locked"), ["cargo-build-1", "--wait", "0", "--", "env", "-u", "AC_LOCKED_HELD", process.execPath, "--input-type=module", "-e", script], { encoding: "utf8" }),
  );
  assert.equal(run.status, 0, run.stderr);
  const result = JSON.parse(run.stdout);
  assert.deepEqual(result.removed, [free]);
  assert.deepEqual([held, refused, slot].map(exists), [true, true, true]);
  assert.equal(result.kept.length, 3);
});

test("a moved folder is never put back: busy or without lsof it waits, and the next sweep finishes it", { skip }, () => {
  const home = fresh();
  const dir = cargoTarget(remote(home));
  const aside = remote(home, `.reclaiming-${process.pid}-wt`);
  const openAside = () => fs.readdirSync(path.dirname(dir)).filter((name) => name === path.basename(aside)).map((name) => path.join(path.dirname(dir), name, "debug", "lib"));
  const first = reclaim(home, { open: openAside });
  assert.deepEqual([first.removed, exists(dir), movedByReclaim(aside)], [[], false, true]);
  assert.match(first.kept[0].why, /a process holds it open; the next reclaim finishes it/);
  const blind = reclaim(home, { open: () => null, alive: () => false });
  assert.deepEqual([blind.removed, exists(dir), movedByReclaim(aside)], [[], false, true]);
  assert.deepEqual(reclaim(home, { alive: () => false }).removed, [dir]);
  assert.deepEqual(fs.readdirSync(path.dirname(dir)), [], "the record goes with the folder");
});

test("a delete cut short is never handed back to a build, even when lsof is gone, and is finished later", { skip: skip || (process.getuid() === 0 && "root can't be refused") }, () => {
  const home = fresh();
  const [stuck, free] = ["stuck", "wt"].map((name) => cargoTarget(remote(home, name)));
  const aside = remote(home, `.reclaiming-${process.pid}-stuck`);
  fs.chmodSync(path.join(stuck, "debug", "build", "ui"), 0o500);
  assert.deepEqual(reclaim(home).removed, [free]);
  assert.equal(exists(path.join(aside, "CACHEDIR.TAG")), false, "the delete had begun");
  assert.deepEqual(reclaim(home, { open: () => null, alive: () => false }).removed, []);
  assert.deepEqual([exists(stuck), movedByReclaim(aside)], [false, true]);
  fs.chmodSync(path.join(aside, "debug", "build", "ui"), 0o700);
  fs.chmodSync(path.dirname(aside), 0o500);
  assert.deepEqual(reclaim(home, { alive: () => false }).removed, [], "emptied, but the folder itself can't go yet");
  fs.chmodSync(path.dirname(aside), 0o700);
  assert.equal(movedByReclaim(aside), true);
  assert.deepEqual(reclaim(home, { alive: () => false }).removed, [stuck]);
  assert.deepEqual(fs.readdirSync(path.dirname(aside)), []);
});

test("the configured warm root, everything in it and a folder that holds it are never reclaimed, even through a link", { skip }, () => {
  const home = fresh();
  const profile = cargoTarget(remote(home, "test"));
  write(path.join(profile, ".warm-main.json"), "{}");
  const holder = cargoTarget(remote(home, "holder"));
  const snapshots = path.dirname(profile);
  fs.symlinkSync(snapshots, path.join(home, "link"));
  const respelled = path.join(home, "ARDIA-REMOTE", "Target");
  for (const warm of [snapshots, path.join(home, "link"), profile, ...(exists(respelled) ? [respelled] : [])]) {
    assert.equal(reclaim(home, { env: { ARDIA_WARM_ROOT: warm } }).removed.includes(profile), false, warm);
  }
  assert.equal(exists(profile), true);
  fs.rmSync(holder, { recursive: true, force: true });
  cargoTarget(holder);
  assert.deepEqual(reclaim(home, { env: { ARDIA_WARM_ROOT: path.join(holder, "warm", "not-made-yet") } }).removed, [profile]);
  assert.equal(exists(holder), true);
});

test("a recorded leftover inside the warm root is kept, even though its record is right", { skip }, () => {
  const home = fresh();
  const aside = remote(home, ".reclaiming-999991-wt");
  setAsideWhenIdle({ from: cargoTarget(remote(home)), to: aside, usedBeforeMs: later() }, { open: () => [] });
  const inside = reclaim(home, { alive: () => false, env: { ARDIA_WARM_ROOT: path.dirname(aside) } });
  assert.deepEqual([inside.removed, exists(aside)], [[], true]);
  assert.match(inside.kept[0].why, /warm snapshots/);
  assert.deepEqual(reclaim(home, { alive: () => false }).removed, [remote(home)]);
});

test("a published snapshot, what holds it and what sits in it are kept with no setting at all, and a seeded clone still goes", { skip }, () => {
  const home = fresh();
  const [warm, holder, seed] = ["warm", "holder", "seed"].map((name) => cargoTarget(remote(home, name)));
  const snapshots = [cargoTarget(path.join(warm, "test")), cargoTarget(path.join(holder, "deep", "er", "test"))];
  for (const dir of [warm, ...snapshots]) markPublished(dir);
  fs.rmSync(seed, { recursive: true });
  fs.cpSync(snapshots[0], seed, { recursive: true });
  const swept = reclaim(home);
  assert.deepEqual(swept.removed, [seed]);
  assert.deepEqual(swept.kept.map((kept) => kept.path).sort(), [holder, warm]);
  for (const from of [warm, holder, snapshots[0]]) {
    assert.throws(() => setAsideWhenIdle({ from, to: `${from}-aside`, usedBeforeMs: later() }, { open: () => [] }), /published warm snapshot/, "refused again at the move");
  }
  const inside = fresh();
  const target = cargoTarget(remote(inside));
  markPublished(path.join(inside, "ardia-remote"));
  assert.deepEqual([reclaim(inside).removed, exists(target)], [[], true]);
});

test("a snapshot whose marker can't be read, or that was moved from where it was published, is still kept", { skip }, () => {
  const home = fresh();
  const [torn, moved] = ["torn", "moved"].map((name) => cargoTarget(remote(home, name)));
  write(path.join(torn, ".warm-main-published.json"), "{");
  const published = cargoTarget(path.join(home, "warm", "test"));
  markPublished(published);
  fs.rmSync(moved, { recursive: true });
  fs.renameSync(published, moved);
  assert.deepEqual([reclaim(home).removed, exists(torn), exists(moved)], [[], true, true]);
});

test("an unmarked snapshot is kept through the installed LaunchAgent's root, and a plist that can't be read stops the sweep", { skip }, () => {
  const home = fresh();
  const snapshot = cargoTarget(remote(home, "warm & main"));
  const plist = path.join(home, "Library", "LaunchAgents", "com.ardia.warm-main.plist");
  write(plist, launchdPlist({ log: "/dev/null", path: "/bin", environment: { ARDIA_WARM_ROOT: snapshot } }));
  assert.deepEqual([reclaim(home).removed, exists(snapshot)], [[], true]);
  write(plist, "bplist00");
  assert.throws(() => reclaim(home), /isn't an XML plist/);
  assert.equal(exists(snapshot), true);
  fs.rmSync(plist);
  assert.deepEqual(reclaim(home).removed, [snapshot], "only the plist said so");
});

test("a stale record that can't be removed is named, and the sweep carries on", { skip: skip || (process.getuid() === 0 && "root can't be refused") }, () => {
  const home = fresh();
  const dir = cargoTarget(remote(home));
  const locked = path.join(home, "ardia", "target");
  const gone = path.join(locked, ".reclaiming-999991-agent-run-x");
  write(recordOf(gone), JSON.stringify({ from: path.join(locked, "agent-run-x"), to: gone, dev: 1, ino: 1 }));
  fs.chmodSync(locked, 0o500);
  const lines = [];
  try {
    assert.deepEqual(reclaim(home, { alive: () => false, log: (line) => lines.push(line) }).removed, [dir]);
  } finally {
    fs.chmodSync(locked, 0o700);
  }
  assert.ok(lines.some((line) => line.startsWith(`build-folders: skipped ${recordOf(gone)}: EACCES`)), lines.join("\n"));
});

test("a root that can't be read is named and skipped, and the other one is still swept", { skip: skip || (process.getuid() === 0 && "root can't be refused") }, () => {
  const home = fresh();
  const dir = cargoTarget(remote(home));
  const unreadable = path.dirname(cargoTarget(slotFolder(home)));
  fs.chmodSync(unreadable, 0o000);
  const lines = [];
  try {
    assert.deepEqual(reclaim(home, { log: (line) => lines.push(line) }).removed, [dir]);
  } finally {
    fs.chmodSync(unreadable, 0o700);
  }
  assert.ok(lines.some((line) => line.startsWith(`build-folders: skipped ${unreadable}: EACCES`)), lines.join("\n"));
});

test("the idle limit is 6 h, never under 3, and 0 in the environment turns the sweep off", () => {
  assert.deepEqual([idleHoursFrom({}), idleHoursFrom({ ARDIA_BUILD_FOLDER_IDLE_HOURS: "0" }), idleHoursFrom({}, "12")], [6, 0, 12]);
  for (const hours of ["0", "1", "soon"]) assert.throws(() => idleHoursFrom({}, hours), RangeError);
});

function prepare(repo, { target = null, named = null, seed = "1", git = true } = {}) {
  if (git) spawnSync("git", ["init", "-q", repo]);
  write(path.join(repo, "Cargo.toml"));
  const env = { ...process.env, ARDIA_WARM_ROOT: path.join(repo, "none"), ARDIA_WARM_SEED: seed, ...(named && { CARGO_TARGET_DIR: named }) };
  if (!named) delete env.CARGO_TARGET_DIR;
  const result = spawnSync("bash", ["-c", '. "$1" && shift && ardia_warm_prepare "$@"', "bash", path.join(here, "..", "lib", "warm-seed.sh"), ...(target ? [target] : [])], { cwd: repo, env, encoding: "utf8" });
  assert.deepEqual([result.status, result.stderr], [0, ""]);
}
const marker = (dir) => fs.lstatSync(path.join(dir, ".ardia-last-used"), { throwIfNoEntry: false });

test("the last-used marker goes into a target with files, and an empty one stays empty so it can still be seeded", () => {
  const home = fresh();
  const [empty, used] = [path.join(home, "empty"), cargoTarget(path.join(home, "used"))];
  fs.mkdirSync(empty);
  for (const target of [empty, used]) prepare(path.join(home, "repo"), { target });
  assert.deepEqual(fs.readdirSync(empty), []);
  assert.equal(marker(used).isFile(), true);
});

test("a target counts as used with seeding turned off, and from a synced copy that isn't a git checkout", () => {
  const home = fresh();
  const [optedOut, synced] = ["opted-out", "synced"].map((name) => cargoTarget(path.join(home, name)));
  prepare(path.join(home, "repo"), { target: optedOut, seed: "0" });
  prepare(path.join(home, "copy"), { named: synced, git: false });
  assert.deepEqual([optedOut, synced].map((dir) => marker(dir)?.isFile()), [true, true]);
});

test("a tracked symlink in place of the marker or the record never reaches the file it points to", { skip }, () => {
  const home = fresh();
  const repo = path.join(home, "repo");
  const victim = path.join(home, "victim");
  for (const text of ["precious", null]) {
    if (text) write(victim, text);
    else fs.rmSync(victim);
    const target = cargoTarget(path.join(repo, "target"));
    fs.rmSync(path.join(target, ".ardia-last-used"), { force: true });
    fs.symlinkSync("../../victim", path.join(target, ".ardia-last-used"));
    prepare(repo);
    assert.equal(exists(victim) ? fs.readFileSync(victim, "utf8") : null, text, "neither emptied nor created");
    assert.equal(marker(target).isFile(), true, "the link itself is replaced");
  }
  write(victim, "precious");
  const aside = remote(home, ".reclaiming-999991-wt");
  const folder = cargoTarget(remote(home));
  fs.symlinkSync(victim, recordOf(aside));
  setAsideWhenIdle({ from: folder, to: aside, usedBeforeMs: later() }, { open: () => [] });
  assert.equal(fs.readFileSync(victim, "utf8"), "precious");
  assert.equal(movedByReclaim(aside), true);
});

test("a target/ that links out of the checkout gets no marker unless CARGO_TARGET_DIR names it; an odd marker is left alone", () => {
  const home = fresh();
  const repo = path.join(home, "repo");
  const elsewhere = path.join(home, "elsewhere");
  write(path.join(elsewhere, "plan.md"));
  fs.mkdirSync(repo);
  fs.symlinkSync(elsewhere, path.join(repo, "target"));
  prepare(repo);
  assert.deepEqual(fs.readdirSync(elsewhere), ["plan.md"]);
  prepare(repo, { named: path.join(repo, "target") });
  assert.equal(marker(elsewhere).isFile(), true);
  const odd = path.join(home, "odd");
  write(path.join(odd, ".ardia-last-used", "keep"));
  prepare(repo, { target: odd });
  assert.equal(exists(path.join(odd, ".ardia-last-used", "keep")), true);
});
