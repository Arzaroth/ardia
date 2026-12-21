import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { LOW_DISK_STATUS, guardCommand } from "./disk-guard.mjs";

const skip = process.platform === "win32" && "needs process groups";
const root = mkdtempSync(join(tmpdir(), "disk-guard-"));
test.after(() => rmSync(root, { recursive: true, force: true }));
let serial = 0;

function growing() {
  const dir = join(root, String(serial++));
  mkdirSync(dir);
  const pids = join(dir, "pids");
  const command = ["bash", "-c", 'trap "" TERM; sleep 600 & echo "$$ $!" >"$0"; wait; wait', pids];
  const ready = () => existsSync(pids) && readFileSync(pids, "utf8").trim() !== "";
  const alive = () => readFileSync(pids, "utf8").trim().split(" ").filter((pid) => {
    try {
      process.kill(Number(pid), 0);
      return true;
    } catch {
      return false;
    }
  });
  return { dir, command, ready, alive };
}

const base = { volume: root, intervalMs: 10, graceMs: 300, signals: new EventEmitter(), spawnOptions: { stdio: "ignore" } };

test("the build and its children stop as soon as free space drops below the floor, even when they ignore TERM", { skip }, async () => {
  const job = growing();
  const result = await guardCommand({ ...base, command: job.command, floorBytes: 20, cleanup: [job.dir], freeBytes: () => (job.ready() ? 19 : 20) });
  assert.deepEqual(result, { status: LOW_DISK_STATUS, reason: "low-disk" });
  assert.deepEqual(job.alive(), []);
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
