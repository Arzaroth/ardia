import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { endProcessesNaming } from "./scratch-processes.mjs";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const skip = process.platform === "win32" && "needs ps and bash";

async function until(ready, what) {
  for (const deadline = Date.now() + 20_000; !ready(); ) {
    assert.ok(Date.now() < deadline, `timed out waiting for ${what}`);
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

async function folderWithAWriter(t) {
  const folder = mkdtempSync(join(tmpdir(), "scratch-processes-"));
  const late = join(folder, "gh.log");
  const script = join(folder, "writer.sh");
  writeFileSync(script, `while :; do mkdir -p "${folder}"; echo late >> "${late}"; sleep 0.005; done\n`);
  const writer = spawn("bash", [script], { detached: true, stdio: "ignore" });
  const ended = once(writer, "exit");
  t.after(async () => {
    writer.kill("SIGKILL");
    await ended;
    rmSync(folder, { recursive: true, force: true });
  });
  await until(() => existsSync(late), "the writer's first line");
  return { folder, late, ended };
}

test("a process a test left behind writes into the folder again after the delete", { skip }, async (t) => {
  const { folder, late } = await folderWithAWriter(t);
  try {
    rmSync(folder, { recursive: true, force: true });
  } catch (error) {
    assert.equal(error.code, "ENOTEMPTY");
  }
  await until(() => existsSync(late), "the writer to come back");
});

test("once the processes naming the folder have ended, it stays deleted", { skip }, async (t) => {
  const { folder, ended } = await folderWithAWriter(t);
  await endProcessesNaming(folder);
  rmSync(folder, { recursive: true, force: true });
  assert.deepEqual(await ended, [null, "SIGKILL"]);
  assert.ok(!existsSync(folder));
});

test("a process that won't end is named instead of waited for", { skip }, async (t) => {
  const { folder } = await folderWithAWriter(t);
  await assert.rejects(endProcessesNaming(folder, -1), /still running in .*\n.*writer\.sh/);
});

test("script tests end their background processes instead of retrying the delete", () => {
  const files = execFileSync("git", ["-C", repo, "ls-files", "-z", "scripts/*.test.mjs", "scripts/*-fixtures.mjs", ".github/*.test.cjs"], { encoding: "utf8", maxBuffer: 1 << 26 }).split("\0").filter((file) => file && existsSync(join(repo, file)) && file !== "scripts/lib/scratch-processes.test.mjs");
  const text = (file) => readFileSync(join(repo, file), "utf8");
  assert.deepEqual(files.filter((file) => /\bmaxRetries\b/.test(text(file))), [], "a delete with retries");
  const startsWatchers = files.filter((file) => /["']ci-status["']/.test(text(file)));
  assert.deepEqual(startsWatchers, ["scripts/agent/ci-status-fixtures.mjs", "scripts/agent/run.test.mjs"]);
  assert.deepEqual(startsWatchers.filter((file) => !text(file).includes("await endProcessesNaming(scratch);")), []);
});
