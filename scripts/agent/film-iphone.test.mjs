import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const script = join(root, "scripts/agent/film-iphone");

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), "film-iphone-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function plan(t, scenario) {
  const file = join(scratch(t), "scenario.txt");
  writeFileSync(file, scenario);
  return spawnSync("python3", ["-I", "-B", script, "--scenario", file, "--before", "HEAD", "--dry-run"], { encoding: "utf8" });
}

function python(body) {
  const load = `import importlib.machinery, importlib.util, sys\nloader = importlib.machinery.SourceFileLoader("film", sys.argv[1])\nfilm = importlib.util.module_from_spec(importlib.util.spec_from_loader("film", loader))\nloader.exec_module(film)\n`;
  const ran = spawnSync("python3", ["-I", "-B", "-c", load + body, script], { encoding: "utf8" });
  assert.equal(ran.status, 0, ran.stderr);
  return ran.stdout.trim();
}

test("a scenario becomes one run on the iPhone app's CI Mac that carries its own steps", (t) => {
  const scenario = "setting privacy.clearDataOnExit\nlaunch -ArdiaPageURL https://example.com/?a=1 -ArdiaColorScheme light\ntap Tabs\nhome\nreturn\nwait 2.5\nlaunch\nshot end\n";
  const ran = plan(t, scenario);
  assert.equal(ran.status, 0, ran.stderr);
  assert.match(ran.stdout, /7 steps, settings privacy\.clearDataOnExit/);
  assert.match(ran.stdout, /gh workflow run film-iphone\.yml --repo ardia-browser\/ardia --ref main .* after=[0-9a-f]{40} .* before=[0-9a-f]{40} /);
  assert.equal(Buffer.from(/ steps=(\S+)/.exec(ran.stdout)[1], "base64").toString(), scenario);
});

test("a mistake in a scenario is named by line before any run starts", (t) => {
  const wrong = {
    "launch\nback": /line 2: unknown step 'back'/,
    "home now": /line 1: home takes nothing/,
    tap: /line 1: tap takes a value/,
    "launch\nsetting tabs.deckGrid": /line 2: settings come before the first step/,
    "setting CLEAR_DATA_ON_EXIT": /line 1: setting can't take/,
    "launch https://a.example": /line 1: launch can't take/,
    "swipe sideways": /line 1: swipe can't take/,
    "\n\n": /no steps/,
  };
  for (const [scenario, said] of Object.entries(wrong)) {
    const ran = plan(t, scenario);
    assert.equal(ran.status, 2, scenario);
    assert.match(ran.stderr, said);
  }
});

test("a setting can't carry SQL, and an address or a screenshot name can't leave its place", (t) => {
  for (const step of ["setting a.b', 'x'); DROP TABLE tabs; --", "open https://a.example/'$(id)'", "open file:///etc/hosts", "shot ../../x", "launch -A $(id)"]) {
    assert.equal(plan(t, step).status, 2, step);
  }
});

test("only stretches where nothing moves are cut, down to two seconds", () => {
  assert.equal(python("print(film.moving_parts([1.0, 12.0], [9.0], 20.0))"), "[(0.0, 3.0), (9.0, 14.0)]");
  assert.equal(python("print(film.moving_parts([], [], 5.0))"), "[(0.0, 5.0)]");
  assert.equal(python("print(film.moving_parts([1.0], [3.1], 6.0))"), "[(0.0, 6.0)]");
});

test("the workflow takes what the script sends and refuses anything else", (t) => {
  const workflow = readFileSync(join(root, ".github/workflows/film-iphone.yml"), "utf8");
  const check = workflow.match(/- name: Inputs\n        run: \|\n((?: {10}.*\n)+)/)[1];
  for (const [, most] of check.matchAll(/\{\d+,(\d+)\}/g)) assert.ok(Number(most) <= 255, "macOS's bash refuses a repeat count over 255");
  const command = plan(t, "launch\nwait 1\n").stdout;
  const sent = Object.fromEntries([...command.matchAll(/-f (\w+)=(\S+)/g)].map(([, name, value]) => [name.toUpperCase(), value]));
  const answer = (changed) => spawnSync("bash", ["-c", check], { encoding: "utf8", env: { PATH: process.env.PATH, ...sent, ...changed } }).status;
  assert.equal(answer({}), 0);
  for (const changed of [{ NONCE: "a b" }, { AFTER: "main" }, { BEFORE: "$(id)" }, { STEPS: "" }, { STEPS: "a;b" }, { STEPS: "A".repeat(16001) }]) assert.equal(answer(changed), 1, JSON.stringify(changed).slice(0, 80));
});

test("the workflow builds only commits of this repository, and checks before the paid Mac starts", (t) => {
  const workflow = readFileSync(join(root, ".github/workflows/film-iphone.yml"), "utf8");
  assert.match(workflow, /\n  film:\n(    .*\n)*?    needs: commits\n/);
  const check = workflow.match(/- name: Commits\n        run: \|\n((?: {10}.*\n)+)/)[1];
  const bin = scratch(t);
  const tool = (name, body) => {
    writeFileSync(join(bin, name), `#!/bin/bash\n${body}\n`);
    chmodSync(join(bin, name), 0o755);
  };
  const [branch, onMain, parent, fork] = ["a", "b", "c", "d"].map((digit) => digit.repeat(40));
  tool("git", `printf '%s\\trefs/heads/mine\\n' ${branch}`);
  tool("gh", `case "$2" in */compare/main...${onMain}|*/compare/${branch}...${parent}) echo behind ;; */compare/main...${branch}) echo ahead ;; *) echo diverged ;; esac`);
  const answer = (after, before) => spawnSync("bash", ["--noprofile", "--norc", "-eo", "pipefail", "-c", check], { encoding: "utf8", env: { PATH: `${bin}:${process.env.PATH}`, GITHUB_REPOSITORY: "ardia-browser/ardia", AFTER: after, BEFORE: before } }).status;
  assert.equal(answer(branch, onMain), 0);
  assert.equal(answer(branch, parent), 0);
  assert.equal(answer(onMain, onMain), 0);
  assert.equal(answer(fork, onMain), 1);
  assert.equal(answer(branch, fork), 1);
  assert.equal(answer(parent, onMain), 1);
  tool("gh", "exit 1");
  assert.equal(answer(branch, onMain), 1);
  tool("git", "exit 1");
  assert.notEqual(answer(branch, branch), 0);
});

test("a commit that isn't on a branch of this repository is refused before a run starts", (t) => {
  const dir = scratch(t);
  const git = (cwd, ...command) => {
    const ran = spawnSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...command], { cwd, encoding: "utf8" });
    assert.equal(ran.status, 0, ran.stderr);
    return ran.stdout.trim();
  };
  const [origin, clone] = [join(dir, "origin"), join(dir, "clone")];
  git(dir, "init", "-q", "--bare", "-b", "main", origin);
  git(dir, "clone", "-q", origin, clone);
  const commit = () => {
    git(clone, "commit", "-q", "--allow-empty", "--no-verify", "-m", "x");
    return git(clone, "rev-parse", "HEAD");
  };
  git(clone, "checkout", "-q", "-b", "main");
  const main = commit();
  git(clone, "push", "-q", "--no-verify", "origin", "main");
  git(clone, "checkout", "-q", "-b", "mine");
  const [older, head] = [commit(), commit()];
  git(clone, "push", "-q", "--no-verify", "origin", "mine");
  const unpushed = commit();
  const asks = `print([film.in_this_repository(*asked) for asked in (("${main}",), ("${head}",), ("${older}",), ("${older}", "${head}"), ("${unpushed}",))])`;
  assert.equal(python(`import pathlib\nfilm.ROOT = pathlib.Path(${JSON.stringify(clone)})\n${asks}`), "[True, True, False, True, False]");
});

test("a run is red when it couldn't film or the after side failed, not when the before side did", () => {
  assert.equal(python(`print([film.verdict({"before": before, "after": after, "failed": failed}) for before, after, failed in (([], [], None), (["x"], [], None), ([], ["x"], None), ([], [], "x"))])`), "[0, 0, 1, 1]");
});

test("a failed step is reported, and so are steps that never finished", () => {
  assert.equal(python(`print(film.problems_in("FILM-STEP tap Tabs\\nFILM-PROBLEM tap Tabs: not on screen"))`), "['tap Tabs: not on screen']");
  assert.equal(python(`print(film.problems_in("FILM-STEP launch\\nFILM-DONE"))`), "[]");
  assert.match(python(`print(film.problems_in("Testing failed: crashed"))`), /the steps never finished/);
  assert.equal(python(`print(film.problems_in("Steps.swift:29: error: no keyboard focus\\nFILM-DONE", 65))`), "['XCTest failed (65):\\nSteps.swift:29: error: no keyboard focus']");
  assert.equal(python(`print(film.problems_in("FILM-PROBLEM tap Tabs: not on screen", 65))`), "['tap Tabs: not on screen']");
});

test("the XCUITest takes every step the scenario allows", () => {
  const steps = readFileSync(join(root, "scripts/agent/film-iphone-steps.swift"), "utf8");
  const verbs = JSON.parse(python("import json\nprint(json.dumps(sorted((film.ALONE | film.OPTIONAL | film.WITH_VALUE) - {'setting', 'tap', 'expect'})))"));
  for (const verb of verbs) assert.ok(steps.includes(`case "${verb}"`), verb);
  assert.ok(steps.includes(python("print(film.PACKAGE)")));
});

test("the runner's half refuses any machine but a CI runner's virtual Mac and changes nothing there", (t) => {
  const dir = scratch(t);
  for (const file of ["scripts/agent/film-iphone", "scripts/agent/film-iphone-steps.swift"]) cpSync(join(root, file), join(dir, file));
  mkdirSync(join(dir, "target/film-iphone"), { recursive: true });
  writeFileSync(join(dir, "target/film-iphone/kept.mp4"), "an earlier recording");
  const bin = join(dir, "bin");
  mkdirSync(bin);
  for (const tool of ["git", "xcrun", "xcodebuild", "brew", "rustup", "sqlite3"]) {
    writeFileSync(join(bin, tool), `#!/bin/bash\necho "${tool} $*" >> "${dir}/called"\n`);
    chmodSync(join(bin, tool), 0o755);
  }
  const sysctl = (answer) => {
    writeFileSync(join(bin, "sysctl"), `#!/bin/bash\n${answer}\n`);
    chmodSync(join(bin, "sysctl"), 0o755);
  };
  const state = () => readdirSync(dir, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile() && entry.name !== "sysctl").map((entry) => join(entry.parentPath, entry.name)).sort().map((path) => [path, readFileSync(path, "utf8")]);
  const before = state();
  const interpreter = spawnSync("python3", ["-c", "import sys; print(sys.executable)"], { encoding: "utf8" }).stdout.trim();
  const { GITHUB_ACTIONS: _actions, ...elsewhere } = process.env;
  const machines = [[{}, "echo 0"], [{}, "echo 1"], [{ GITHUB_ACTIONS: "true" }, "echo 0"], [{ GITHUB_ACTIONS: "true" }, "exit 1"], [{ GITHUB_ACTIONS: "false" }, "echo 1"]];
  for (const [machine, answer] of machines) {
    sysctl(answer);
    const steps = Buffer.from("launch").toString("base64");
    const ran = spawnSync(interpreter, ["-I", "-B", join(dir, "scripts/agent/film-iphone"), "--on-runner", "--after", "HEAD", "--before", "HEAD", "--steps", steps], { cwd: dir, encoding: "utf8", env: { ...elsewhere, RUNNER_TEMP: dir, ...machine, PATH: `${bin}:${process.env.PATH}` } });
    assert.equal(ran.status, 2, JSON.stringify([machine, answer]));
    assert.match(ran.stderr, /only runs on a CI runner's virtual Mac/);
    assert.deepEqual(state(), before, JSON.stringify([machine, answer]));
  }
});
