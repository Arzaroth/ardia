import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { cli, gitIn, held, readLane, waitForLane, writeLane } from "./ci-lane.mjs";

const START = Date.parse("2026-12-22T03:00:00Z");

function clone(t) {
  const root = mkdtempSync(join(tmpdir(), "ci-lane-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const run = (cwd, ...args) => execFileSync("git", args, { cwd, encoding: "utf8" });
  run(root, "init", "-q", "--bare", "origin.git");
  const [here, there] = ["here", "there"].map((name) => {
    run(root, "init", "-q", name);
    const dir = join(root, name);
    run(dir, "remote", "add", "origin", join(root, "origin.git"));
    run(dir, "config", "user.name", "t");
    run(dir, "config", "user.email", "t@localhost");
    return dir;
  });
  return { root, here, there };
}

test("a release set in one clone holds another until it is given back, without the GitHub API", async (t) => {
  const { here, there } = clone(t);
  const lines = [];
  const at = (cwd) => ({ cwd, now: () => START, log: (line) => lines.push(line) });
  assert.deepEqual(readLane(gitIn(there)), { mode: "normal" });
  assert.equal(await cli(["release", "--minutes", "90", "--reason", "nightly 2"], at(here)), 0);
  await cli(["show"], at(there));
  await cli(["normal"], at(here));
  await cli(["show"], at(there));
  assert.deepEqual(lines, ["CI is held for a release until 2026-12-22T04:30:00.000Z", "release until 2026-12-22T04:30:00.000Z: nightly 2", "normal"]);
});

test("a waiting run starts when the machines are given back, and at the end time when nobody gives them back", async (t) => {
  const { here, there } = clone(t);
  const until = new Date(START + 10 * 60_000).toISOString();
  for (const [givenBackAfter, expected] of [[3, 3], [Infinity, 10]]) {
    writeLane(gitIn(here), { mode: "release", reason: "nightly 2", until });
    let now = START;
    const said = [];
    await waitForLane(gitIn(there), {
      now: () => now,
      log: (line) => said.push(line),
      sleep: async (ms) => {
        now += ms;
        if (now - START >= givenBackAfter * 60_000) writeLane(gitIn(here), { mode: "normal" });
      },
    });
    assert.equal((now - START) / 60_000, expected);
    assert.equal(said.length, 1);
  }
});

test("a switch that is missing, broken, unreachable or set too far ahead holds nobody", async (t) => {
  const { root, here, there } = clone(t);
  const never = { now: () => START, sleep: () => assert.fail("waited"), log: () => {} };
  await waitForLane(gitIn(there), never);
  for (const lane of [{ mode: "release" }, { mode: "release", until: "soon" }, { mode: "release", until: "2027-12-22T03:00:00Z" }, { mode: "release", until: "2026-12-22T02:59:00Z" }, null, "release"]) {
    writeLane(gitIn(here), lane ?? { mode: undefined });
    await waitForLane(gitIn(there), never);
  }
  rmSync(join(root, "origin.git"), { recursive: true });
  const lane = readLane(gitIn(there));
  assert.equal(held(lane, START), false);
  assert.ok(lane.unread);
});

test("a release's own runs pass, and a hold without an end or a reason is refused", async (t) => {
  const { here } = clone(t);
  writeLane(gitIn(here), { mode: "release", reason: "nightly 2", until: new Date(START + 60_000).toISOString() });
  assert.equal(await cli(["wait"], { cwd: here, env: { ARDIA_CI_LANE: "release" }, now: () => START, sleep: () => assert.fail("waited") }), 0);
  t.mock.method(console, "error", () => {});
  for (const args of [["release"], ["release", "--minutes", "30"], ["release", "--minutes", "0", "--reason", "x"], ["release", "--minutes", "241", "--reason", "x"], ["release", "--reason", "x"], ["pause"], []]) assert.equal(await cli(args, { cwd: here }), 2, args.join(" "));
});
