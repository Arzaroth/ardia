import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { feelSamples, firstPresent, stallsOf, worstGap } from "./feel.mjs";
import { DISK_FLOOR_GB, buildersIn, loadPlan, pooledRows, refusals, reportTable, roundOrder, spread } from "./pressure.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const free = { platform: "darwin", ownerMac: false, onBattery: false, freeGb: 80, builders: [] };

test("a Mac that can't take the load is refused, each reason named", () => {
  assert.deepEqual(refusals(free), []);
  for (const [change, reason] of [[{ platform: "linux" }, /macOS only/], [{ ownerMac: true }, /owner's working Mac/], [{ onBattery: true }, /battery/], [{ freeGb: DISK_FLOOR_GB - 0.5 }, /29 GB/], [{ freeGb: NaN }, /floor/], [{ builders: ["rustc", "rustc"] }, /\(rustc\)/]]) {
    const problems = refusals({ ...free, ...change });
    assert.equal(problems.length, 1);
    assert.match(problems[0], reason);
  }
});

test("compilers are found by name, not by a path or an argument that mentions one", () => {
  assert.deepEqual(buildersIn("/Users/x/.cargo/bin/cargo\n/usr/bin/clang\n/x/cargo-notes\n/sbin/launchd\n"), ["cargo", "clang"]);
});

test("rounds alternate which condition goes first", () => {
  assert.deepEqual([0, 1, 2].map((r) => roundOrder(r)[0]), ["idle", "pressure", "idle"]);
});

test("the load covers every core, half of it user-interactive, and never asks for more than the RAM", () => {
  assert.deepEqual(loadPlan({ cores: 12, memBytes: 24 * 2 ** 30, fraction: 0.75 }), { threads: 12, interactive: 6, memoryMb: 18432 });
  assert.equal(loadPlan({ cores: 1, memBytes: 2 ** 30, fraction: 9 }).memoryMb, 1024);
});

test("a response is the first frame after the input, and a frame just before it voids the sample", () => {
  assert.deepEqual(firstPresent([100, 512, 530], 500), { ms: 12, noisy: false });
  assert.equal(firstPresent([480, 512], 500).noisy, true);
  assert.ok(Number.isNaN(firstPresent([100], 500).ms));
});

test("the worst gap looks only inside the motion", () => {
  assert.equal(worstGap([0, 501, 510, 560, 570, 5000], 500, 900), 50);
  assert.ok(Number.isNaN(worstGap([501, 510], 500, 900)));
});

test("stalls count only turns after the run settled", () => {
  assert.deepEqual(stallsOf([[10, 4000], [100, 120], [200, 300]], 50), { longest: 300, over: { 100: 2, 250: 1, 1000: 0 } });
});

test("a missed frame is a lost sample, never a fast one", () => {
  const run = feelSamples({ actions: [{ kind: "key", at: 500, presents: true }, { kind: "tabSwitch", at: 1, ms: 40 }, { kind: "sidebar", at: 900, presents: true, gaps: true }], presents: [505], turns: [], from: 0 });
  assert.deepEqual(run.samples.key, [5]);
  assert.deepEqual(run.samples.tabSwitch, [40]);
  assert.ok(Number.isNaN(run.samples.sidebar[0]));
  assert.equal(run.samples.tabSwitchGap, undefined);
});

test("the table puts idle and pressure side by side for both builds", () => {
  const feel = (ms) => ({ samples: { key: [ms], newTab: [], tabSwitch: [], sidebar: [], sidebarGap: [], swipe: [], swipeGap: [], scroll: [], scrollGap: [] }, stalls: { longest: ms * 2, over: { 100: 0, 250: 0, 1000: 0 } } });
  const table = reportTable({ control: { idle: [{ launch: [], feel: [feel(10)] }], pressure: [{ launch: [], feel: [feel(90)] }] }, candidate: { idle: [{ launch: [], feel: [feel(9)] }], pressure: [{ launch: [], feel: [feel(30)] }] } });
  assert.match(table, /control, idle \| control, pressure \| candidate, idle \| candidate, pressure/);
  assert.match(table, /key press → pixels \| 10 \/ 10 \/ 10 \(1\) \| 90 \/ 90 \/ 90 \(1\) \| 9 \/ 9 \/ 9 \(1\) \| 30 \/ 30 \/ 30 \(1\)/);
  assert.equal(spread([NaN]), null);
  assert.equal(pooledRows([]).every((r) => !r.n), true);
});

test("the load dies with its parent, on its time limit and never starts under the disk floor", { skip: process.platform !== "darwin" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "acload-"));
  try {
    const tool = join(dir, "acload");
    assert.equal(spawnSync("clang", ["-O2", "-Wall", "-Wextra", "-Werror", "-o", tool, join(here, "acload.c")]).status, 0);
    const status = join(dir, "status.json");
    const args = (parent, seconds, floor) => [parent, seconds, 0, 0, 64, 1e6, floor, status].map(String);
    assert.equal(spawnSync(tool, args(process.pid, 1, 0)).status, 0);
    assert.equal(JSON.parse(readFileSync(status, "utf8")).state, "done");
    assert.equal(spawnSync(tool, args(process.pid, 1, 1e9)).status, 3);
    const orphaned = spawnSync("sh", ["-c", `sleep 0.3 & "${tool}" $! 60 0 0 0 1000000 0 "${status}"`], { timeout: 20_000 });
    assert.equal(orphaned.status, 0);
    const parentGone = spawnSync(tool, args(2 ** 22, 1, 0));
    assert.equal(parentGone.status, 1);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the owner's Mac is refused before anything is built or launched", { skip: process.platform !== "darwin" }, () => {
  const out = join(homedir(), "ardia-scratch", `pt${process.pid}`);
  try {
    const run = spawnSync(process.execPath, [join(here, "pressure.mjs"), "--app", "/nowhere/Ardia.app", "--out", out], { encoding: "utf8", env: { ...process.env, PRESSURE_LOCKED: "1", AC_OWNER_MAC_MARKER: here } });
    assert.equal(run.status, 69);
    assert.match(run.stderr, /owner's working Mac/);
    assert.equal(existsSync(join(out, "acload")), false);
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});
