import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { SCRATCH_GIT_CONFIG } from "./scratch-git.mjs";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const HELPER = "scratch-git.mjs";
const WRITES_A_REPOSITORY = /["'`](?:commit|push|fetch|merge|rebase|am|pull|cherry-pick)["'`]|\bgit (?:-C \S+ )?(?:commit|push|fetch|merge|rebase|pull)\b/;

function maintenanceStarts(t, config) {
  const root = mkdtempSync(join(tmpdir(), "scratch-git-test-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const trace = join(root, "trace");
  const env = { ...process.env, GIT_CONFIG_GLOBAL: config, GIT_CONFIG_NOSYSTEM: "1", GIT_TRACE2_EVENT: trace };
  const git = (...args) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@localhost", ...args], { cwd: root, env, stdio: "ignore" });
  git("init", "-q", "--bare", "origin.git");
  git("init", "-q", "work");
  git("-C", "work", "commit", "-q", "--allow-empty", "-m", "one");
  git("-C", "work", "push", "-q", join(root, "origin.git"), "HEAD:refs/heads/main");
  git("-C", "work", "fetch", "-q", join(root, "origin.git"), "main");
  const started = (event) => event.event === "start" && event.argv.includes("maintenance");
  return readFileSync(trace, "utf8").trim().split("\n").map((line) => JSON.parse(line)).filter(started).length;
}

test("git starts no maintenance in a scratch repository, nor in the one that receives a push", (t) => {
  assert.equal(process.env.GIT_CONFIG_GLOBAL, SCRATCH_GIT_CONFIG);
  assert.equal(maintenanceStarts(t, SCRATCH_GIT_CONFIG), 0);
});

test("without the helper git does start it, so the check above can fail", (t) => {
  const plain = join(mkdtempSync(join(tmpdir(), "scratch-git-plain-")), "config");
  t.after(() => rmSync(join(plain, ".."), { recursive: true, force: true }));
  writeFileSync(plain, "");
  assert.ok(maintenanceStarts(t, plain) >= 3);
});

test("every test that writes to a git repository in a scratch folder uses the helper", () => {
  const files = execFileSync("git", ["-C", repo, "ls-files", "-z", "*.test.mjs", "*.test.js", "*.test.ts"], { encoding: "utf8", maxBuffer: 1 << 26 }).split("\0").filter((file) => file && existsSync(join(repo, file)));
  const missing = files.filter((file) => {
    const text = readFileSync(join(repo, file), "utf8");
    return /\bmkdtemp/.test(text) && /\bgit\b/.test(text) && WRITES_A_REPOSITORY.test(text) && !text.includes(HELPER) && !text.includes("maintenance.auto=false");
  });
  assert.deepEqual(missing, [], `import scripts/lib/${HELPER}, or git's detached maintenance can still write while the test deletes its folder`);
});
