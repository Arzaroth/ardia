import assert from "node:assert/strict";
import { test } from "node:test";
import { isStandaloneTest, repository, runBlocks, testFilesNothingRuns } from "./test-files-run.mjs";

const DORMANT_SHELL = "covers only the Windows WebUI shell, which no package starts (scripts/windows/windows.md); #5077 deletes both";
const NOT_RUN = {
  "engine/chromium/src/chrome/browser/ardia/tests/extension_summary.m": "a benchmark that extension_summary.sh runs by hand against a built engine framework",
  "scripts/windows/engine/tests/webui_extension_policy_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_page_evaluation_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_policy_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_process_policy_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_update_policy_test.cc": DORMANT_SHELL,
  "scripts/windows/engine/tests/webui_window_policy_test.cc": DORMANT_SHELL,
};

const repo = repository();
const fixtureTasks = repo.fixtureTasks();
const changed = (path, edit, tasks = fixtureTasks) => {
  const text = edit(repo.read(path));
  assert.notEqual(text, repo.read(path), `the edit changes ${path}`);
  return { ...repo, read: (file) => (file === path ? text : repo.read(file)), fixtureTasks: () => tasks };
};
const orphans = testFilesNothingRuns({ ...repo, fixtureTasks: () => fixtureTasks });
const newOrphans = (edited) => testFilesNothingRuns(edited).filter((path) => !orphans.includes(path));

test("a workflow, script or Cargo target runs every standalone C++ and Python test", () => {
  const unlisted = orphans.filter((path) => !NOT_RUN[path]);
  assert.deepEqual(unlisted, [], "nothing runs these tests: run each from a workflow, or from a script, test or Cargo target a workflow runs");
  const stale = Object.keys(NOT_RUN).filter((path) => !orphans.includes(path));
  assert.deepEqual(stale, [], "these are gone or run now, so take them off the list");
});

test("unhooking any test the Windows engine inputs workflow launches is reported", () => {
  const workflow = ".github/workflows/windows-engine-inputs.yml";
  const launches = repo.read(workflow).split("\n").filter((line) => /^\s+launch(?:_cc)? \S+ .*(?:_test\.(?:cc|py)|test_\w+\.py|ardiacore\/tests$)/.test(line));
  assert.ok(launches.length >= 14, `found ${launches.length} launches`);
  for (const line of launches) {
    const lost = newOrphans(changed(workflow, (text) => text.replace(`${line}\n`, "")));
    assert.ok(lost.length > 0, `nothing noticed the loss of${line}`);
  }
});

test("a path filter or a sparse checkout that names a test doesn't run it", () => {
  const workflow = ".github/workflows/windows-engine-inputs.yml";
  const path = "scripts/windows/engine/tests/region_shape_test.cc";
  const filtered = changed(workflow, (text) => text.replace(/^.*launch_cc region-shape-cc.*\n/m, "").replace(/^( +)- "engine\/patches\/\*\*"\n/m, `$&$1- "${path}"\n`));
  assert.deepEqual(newOrphans(filtered), [path]);
});

test("losing the fixture runner, a suite, an include or a Cargo module is reported", () => {
  const unhooked = changed(".github/workflows/linux-engine-fixtures.yml", (text) => text.replaceAll("scripts/engine/linux-fixtures.sh", "true"));
  assert.ok(newOrphans(unhooked).length > 200);

  const token = "engine/chromium/src/chrome/browser/ardia/tests/test_token_policy.py";
  const withoutToken = { ...repo, fixtureTasks: () => fixtureTasks.split("\n").filter((line) => !line.includes("test_token_policy.py")).join("\n") };
  assert.deepEqual(newOrphans(withoutToken), [token, token.replace("test_token_policy.py", "token_policy/scenarios.cc")].sort());

  const layer = "engine/ardiacore-desktop/tests/test_desktop_layer.py";
  assert.deepEqual(newOrphans(changed(layer, (text) => text.replaceAll("quit_stall_test.cc", ""))), ["engine/ardiacore-desktop/tests/quit_stall_test.cc"]);

  const modules = "crates/ardia-engine/tests/integration/macos/mod.rs";
  assert.deepEqual(newOrphans(changed(modules, (text) => text.replace(/\bmod pip_click;/, ""))), ["crates/ardia-engine/tests/pip_click.cc"]);
});

const fixture = (files) => ({ files: new Set(Object.keys(files)), read: (path) => files[path], fixtureTasks: () => "" });
const step = (run) => `jobs:\n  a:\n    steps:\n      - run: ${run}\n`;

test("a test file runs only when a command names it, discovers it or enters its folder", () => {
  const path = "scripts/tool/test_tool.py";
  const runs = (run, text = "import unittest\nunittest.main()\n") => testFilesNothingRuns(fixture({ [path]: text, ".github/workflows/a.yml": step(run) })).length === 0;
  assert.ok(runs("python3 -I scripts/tool/test_tool.py"));
  assert.ok(runs("python3 -m unittest discover -s scripts/tool"));
  assert.ok(runs("python3 -m unittest discover -s scripts/tool -p 'test_*.py' -v"));
  assert.ok(runs("cd scripts/tool && python3 -m unittest test_tool.ToolTests.test_one"));
  assert.ok(runs('|\n          bash -c "$x"\n          python3 \\\n            scripts/tool/test_tool.py'));
  assert.ok(!runs("python3 scripts/tool/tool.py"));
  assert.ok(!runs("python3 -m unittest discover -s scripts/tool -p 'check_*.py'"));
  assert.ok(!runs("python3 -m unittest discover -s scripts"));
  assert.ok(!runs("cat scripts/tool/test_tool.py"));
  assert.ok(!runs("true # python3 scripts/tool/test_tool.py"));
  assert.ok(!runs("python3 scripts/tool/test_tool.py", "import unittest\n"), "a file with no unittest.main() runs no test on its own");
  assert.ok(runs("python3 -m unittest scripts/tool/test_tool.py", "import unittest\n"));
});

test("a test runs through a script only while a workflow reaches that script", () => {
  const files = {
    "scripts/tool/thing_test.cc": "",
    "scripts/tool/check.sh": '#!/usr/bin/env bash\nc++ "$root/scripts/tool/thing_test.cc" -o "$out"\n',
    ".github/workflows/a.yml": step("bash scripts/tool/check.sh"),
  };
  assert.deepEqual(testFilesNothingRuns(fixture(files)), []);
  assert.deepEqual(testFilesNothingRuns(fixture({ ...files, ".github/workflows/a.yml": step("true") })), ["scripts/tool/thing_test.cc"]);
});

test("run blocks end where their indentation does", () => {
  assert.deepEqual(runBlocks("steps:\n  - run: |\n      one\n\n      two\n    env:\n      A: 1\n  - name: x\n    run: three\n"), ["      one\n\n      two", "three"]);
});

test("every naming style in use counts as a test, and sources and stubs don't", () => {
  for (const path of ["scripts/a/test_b.py", "scripts/a/b_test.py", "scripts/a/b.test.py", "engine/a/b_test.cc", "engine/a/tests/b.mm", "crates/a/tests/b.cc"]) assert.ok(isStandaloneTest(path), path);
  for (const path of ["scripts/a/b.py", "engine/a/tests/support.py", "engine/a/tests/stub.h", "scripts/a/test_gate.cc", "apps/a/test_b.py"]) assert.ok(!isStandaloneTest(path), path);
});
