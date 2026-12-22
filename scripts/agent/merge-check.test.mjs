import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { PACKAGE_INPUTS, mergeCheck, parse, testEnvironment, testsToRun } from "./merge-check.mjs";

const RULE = 'execFileSync("git", ["ls-files"])';

function repository(t) {
  const root = mkdtempSync(join(tmpdir(), "merge-check-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const repo = join(root, "repo");
  const scratch = join(root, "scratch");
  mkdirSync(repo);
  mkdirSync(scratch);
  const git = (...args) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "core.hooksPath=/dev/null", ...args], { cwd: repo, encoding: "utf8" }).trim();
  const commit = (files) => {
    for (const [file, text] of Object.entries(files)) {
      mkdirSync(dirname(join(repo, file)), { recursive: true });
      writeFileSync(join(repo, file), text);
    }
    git("add", "-A");
    git("commit", "-q", "-m", "change");
    return git("rev-parse", "HEAD");
  };
  git("init", "-q", "-b", "main");
  const fork = commit({ "package.json": JSON.stringify({ scripts: { "test:root": 'node --test "scripts/**/*.test.mjs"' } }), "shared.txt": "one\n" });
  const branch = (name, files) => {
    git("checkout", "-q", "-B", name, fork);
    return commit(files);
  };
  const check = (commitId, runTests) => mergeCheck({ repo, commit: commitId, main: "main", scratchRoot: scratch, log: () => {}, runTests });
  return { git, branch, check, scratch };
}

test("a rule test that landed on main runs against a green PR, whichever of the two landed first", (t) => {
  const { git, branch, check, scratch } = repository(t);
  const rule = { "scripts/lib/rule.test.mjs": RULE };
  const file = { "scripts/ci/new.mjs": "breaks the rule" };
  for (const [landed, open] of [[rule, file], [file, rule]]) {
    branch("main", landed);
    const pull = branch("pull", open);
    const seen = [];
    const result = check(pull, (cwd, files) => {
      seen.push(...files, ...readdirSync(join(cwd, "scripts/ci")), ...readdirSync(join(cwd, "scripts/lib")));
      return 1;
    });
    assert.equal(result, 1);
    assert.deepEqual(seen, ["scripts/lib/rule.test.mjs", "new.mjs", "rule.test.mjs"]);
    assert.equal(check(pull, () => 0), 0);
  }
  assert.deepEqual(readdirSync(scratch), []);
  assert.equal(git("worktree", "list").split("\n").length, 1);
});

test("a conflict is reported without running tests, and a crash still removes the scratch checkout", (t) => {
  const { git, branch, check, scratch } = repository(t);
  branch("main", { "shared.txt": "main\n" });
  assert.equal(check(branch("pull", { "shared.txt": "pull\n" }), () => assert.fail("ran")), 3);
  assert.throws(() => check(branch("other", { "other.txt": "x\n" }), () => { throw new Error("stopped"); }), /stopped/);
  assert.deepEqual(readdirSync(scratch), []);
  assert.equal(git("worktree", "list").split("\n").length, 1);
});

test("only changed tests that scan the repository run, beside the conventions tests", () => {
  const sources = { "scripts/a.test.mjs": RULE, "scripts/b.test.mjs": "one fixture", "scripts/a.mjs": RULE, "apps/browser/src/conventions.test.mjs": RULE };
  const changed = ["scripts/a.test.mjs", "scripts/b.test.mjs", "scripts/a.mjs", "scripts/deleted.test.mjs"];
  assert.deepEqual(testsToRun({ changed, globs: ["scripts/**/*.test.mjs"], read: (file) => sources[file] || "" }), ["apps/browser/src/conventions.test.mjs", "scripts/a.test.mjs"]);
});

test("tests that list a repository folder count as rules, and ones that list a scratch folder don't", () => {
  const picked = (source) => testsToRun({ changed: ["scripts/a.test.mjs"], globs: ["scripts/**/*.test.mjs"], read: (file) => (file === "scripts/a.test.mjs" ? source : "") }).length === 1;
  for (const source of ["readdirSync(WORKFLOWS)", 'readdirSync(join(REPO, "crates"))', "fs.readdirSync(path.join(repo, top))", 'readdirSync(new URL(".", import.meta.url))']) assert.ok(picked(source), source);
  for (const source of ["readdirSync(scratch)", "fs.readdirSync(env.ARDIA_WARM_ROOT)", "one fixture"]) assert.ok(!picked(source), source);
});

test("a merge that changes the packages stops before any test, whichever side changed them", (t) => {
  const { git, branch, check, scratch } = repository(t);
  const other = { [PACKAGE_INPUTS[1]]: "other\n" };
  branch("main", { "main.txt": "x\n" });
  const changing = branch("pull", other);
  git("checkout", "-q", "main");
  assert.equal(check(changing, () => assert.fail("ran")), 4);
  const pull = branch("pull", { "pull.txt": "x\n" });
  branch("main", other);
  git("checkout", "-q", pull);
  assert.equal(check(pull, () => assert.fail("ran")), 4);
  assert.deepEqual(readdirSync(scratch), []);
});

test("a pull request's tests get no tokens and an empty home folder", (t) => {
  assert.deepEqual(testEnvironment({ PATH: "/bin", GH_TOKEN: "x", SSH_AUTH_SOCK: "y", HOME: "/me" }, "/empty"), { PATH: "/bin", HOME: "/empty", RUSTUP_HOME: "/me/.rustup" });
  const { branch, check, scratch } = repository(t);
  const pull = branch("pull", { "pull.txt": "x\n" });
  assert.equal(check(pull, (cwd, files, env) => { assert.ok(env.HOME.startsWith(scratch)); assert.deepEqual(readdirSync(env.HOME), []); return 0; }), 0);
});

test("a commit is required and unknown flags are refused", () => {
  assert.equal(parse(["abc", "--main", "x"]).main, "x");
  for (const bad of [[], ["--main"], ["abc", "--fast"], ["abc", "--jobs", "0"], ["abc", "def"]]) assert.equal(parse(bad), null, bad.join(" "));
});
