import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { spawnSync } from "node:child_process";
import { EventEmitter } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as pause } from "node:timers/promises";
import { LOW_DISK_STATUS, guardCommand } from "./disk-guard.mjs";

const skip = process.platform === "win32" && "needs process groups";
const root = mkdtempSync(join(tmpdir(), "disk-guard-"));
test.after(() => rmSync(root, { recursive: true, force: true }));
let serial = 0;

function running(pid) {
  try {
    process.kill(pid, 0);
  } catch {
    return false;
  }
  const state = spawnSync("ps", ["-o", "stat=", "-p", String(pid)], { encoding: "utf8" });
  return state.error !== undefined || (state.status === 0 && !state.stdout.trim().startsWith("Z"));
}

async function until(done) {
  for (const deadline = Date.now() + 20_000; Date.now() < deadline; ) {
    if (done()) return;
    await pause(5);
  }
  assert.fail("timed out");
}

function growing() {
  const dir = join(root, String(serial++));
  mkdirSync(dir);
  const pids = join(dir, "pids");
  const command = ["bash", "-c", 'trap "" TERM; sleep 600 & echo "$$ $!" >"$0"; wait; wait', pids];
  const ready = () => existsSync(pids) && readFileSync(pids, "utf8").trim() !== "";
  const alive = () => {
    const states = spawnSync("ps", ["-o", "stat=", "-p", readFileSync(pids, "utf8").trim().replace(" ", ",")], { encoding: "utf8" }).stdout;
    return states.split("\n").map((state) => state.trim()).filter((state) => state && !state.startsWith("Z"));
  };
  return { dir, command, ready, alive };
}

const base = { volume: root, intervalMs: 10, graceMs: 300, signals: new EventEmitter(), spawnOptions: { stdio: "ignore" } };

test("the build and its children stop as soon as free space drops below the floor, even when they ignore TERM", { skip }, async () => {
  const job = growing();
  const result = await guardCommand({ ...base, command: job.command, floorBytes: 20, cleanup: [job.dir], freeBytes: () => (job.ready() ? 19 : 20) });
  assert.deepEqual(result, { status: LOW_DISK_STATUS, reason: "low-disk" });
  assert.deepEqual(job.alive(), []);
});

test("a killed child nobody has reaped doesn't count as running, and a live one does", { skip }, async () => {
  const pidFile = join(root, "zombie");
  const holder = spawn("bash", ["-c", 'sleep 600 & echo "$!" >"$0"; exec sleep 600', pidFile], { stdio: "ignore" });
  try {
    await until(() => existsSync(pidFile) && readFileSync(pidFile, "utf8").trim() !== "");
    const child = Number(readFileSync(pidFile, "utf8"));
    assert.equal(running(child), true);
    await until(() => spawnSync("ps", ["-o", "command=", "-p", String(holder.pid)], { encoding: "utf8" }).stdout.startsWith("sleep"));
    process.kill(child, "SIGKILL");
    await until(() => !running(child));
    assert.doesNotThrow(() => process.kill(child, 0));
  } finally {
    holder.kill("SIGKILL");
  }
});

test("a volume already below the floor starts nothing", { skip }, async () => {
  const job = growing();
  assert.equal((await guardCommand({ ...base, command: job.command, floorBytes: 20, freeBytes: () => 19 })).status, LOW_DISK_STATUS);
  assert.equal(job.ready(), false);
});

test("a dead parent or a signal stops the build and removes its folders", { skip }, async () => {
  for (const cause of ["orphaned", "interrupted"]) {
    const job = growing();
    const staging = join(root, `staging-${cause}`);
    mkdirSync(staging);
    const signals = new EventEmitter();
    const parent = () => {
      if (cause === "interrupted" && job.ready()) signals.emit("SIGTERM");
      return cause === "orphaned" && job.ready() ? 1 : 4242;
    };
    const result = await guardCommand({ ...base, command: job.command, cleanup: [staging], signals, parent });
    assert.equal(result.reason, cause);
    assert.deepEqual(job.alive(), []);
    assert.equal(existsSync(staging), false);
  }
});

test("otherwise the command's own status comes back and nothing is removed; a floor of 0 never reads the disk", { skip }, async () => {
  const freeBytes = () => assert.fail("read the disk");
  assert.deepEqual(await guardCommand({ ...base, command: ["bash", "-c", "exit 7"], cleanup: [root], freeBytes }), { status: 7, reason: null, error: undefined });
  assert.equal(existsSync(root), true);
  assert.equal((await guardCommand({ ...base, command: [join(root, "missing")], freeBytes })).status, 127);
});
