import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const script = join(root, "scripts/agent/film-android");

function plan(t, scenario, ...options) {
  const dir = mkdtempSync(join(tmpdir(), "film-android-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const file = join(dir, "scenario.txt");
  writeFileSync(file, scenario);
  return spawnSync("python3", ["-I", script, "--scenario", file, "--before", "HEAD", "--dry-run", ...options], { encoding: "utf8" });
}

function python(body) {
  const load = `import importlib.machinery, importlib.util, sys\nloader = importlib.machinery.SourceFileLoader("film", sys.argv[1])\nfilm = importlib.util.module_from_spec(importlib.util.spec_from_loader("film", loader))\nloader.exec_module(film)\n`;
  const ran = spawnSync("python3", ["-I", "-B", "-c", load + body, script], { encoding: "utf8" });
  assert.equal(ran.status, 0, ran.stderr);
  return ran.stdout.trim();
}

test("a scenario becomes one Ubuntu run that carries its own steps", (t) => {
  const scenario = "setting CLEAR_DATA_ON_EXIT\nopen https://example.com\ntap Tabs, \n\nwait 2.5\nshot end\n";
  const ran = plan(t, scenario, "--api", "29");
  assert.equal(ran.status, 0, ran.stderr);
  assert.match(ran.stdout, /Android API 29, 4 steps, settings CLEAR_DATA_ON_EXIT/);
  assert.match(ran.stdout, /scripts\/agent\/run --ci --runner ubuntu --artifact target\/film-android /);
  const steps = /--steps (\S+)/.exec(ran.stdout)[1];
  assert.equal(Buffer.from(steps, "base64").toString(), scenario);
});

test("a mistake in a scenario is named by line before any run starts", (t) => {
  const wrong = {
    "open https://a.example\nswipe left": /line 2: unknown step 'swipe'/,
    "home now": /line 1: home takes nothing/,
    tap: /line 1: tap takes a value/,
    "open https://a.example\nsetting DECK_GRID": /line 2: settings come before the first step/,
    "wait soon": /line 1: wait can't take 'soon'/,
    "\n\n": /no steps/,
  };
  for (const [scenario, said] of Object.entries(wrong)) {
    const ran = plan(t, scenario);
    assert.equal(ran.status, 2, scenario);
    assert.match(ran.stderr, said);
  }
});

test("nothing in a step can end the quoting of the command it becomes", (t) => {
  for (const step of ["open https://a.example/'$(id)'", "open https://a.example/`id`", "open file:///etc/hosts", "type a'; id; '", "type $(id)", "shot ../../x"]) {
    assert.equal(plan(t, step).status, 2, step);
  }
});

test("a label matches the start of visible text or an accessibility label", () => {
  const screen = `<hierarchy><node text="" content-desc="Tabs, 1 tab" bounds="[0,100][50,200]"/><node text="Search Tabs" content-desc="" bounds="[60,100][160,200]"/></hierarchy>`;
  const said = python(`tree = film.ElementTree.fromstring(${JSON.stringify(screen)})\nprint(film.found(tree, "Tabs, "), film.found(tree, "Search"), film.found(tree, "tab"))`);
  assert.equal(said, "(25, 150) (110, 150) None");
});
