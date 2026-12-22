import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import test from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./film-windows", import.meta.url));
const driver = readFileSync(new URL("../windows/film-gpui.ps1", import.meta.url), "utf8");
const workflow = readFileSync(new URL("../../.github/workflows/film-windows.yml", import.meta.url), "utf8");
const parse = (scenario) => {
  const code = `
import importlib.machinery, importlib.util, json, sys
sys.dont_write_bytecode = True
loader = importlib.machinery.SourceFileLoader("film", ${JSON.stringify(script)})
film = importlib.util.module_from_spec(importlib.util.spec_from_loader("film", loader))
loader.exec_module(film)
if sys.argv[1:] == ["verbs"]:
    print(json.dumps(sorted(film.VALUES)))
else:
    try:
        print(json.dumps(film.parse_scenario(sys.stdin.read())))
    except ValueError as problem:
        print(json.dumps(str(problem)))
`;
  const done = spawnSync("python3", ["-c", code, ...(scenario === undefined ? ["verbs"] : [])], { encoding: "utf8", input: scenario ?? "" });
  assert.equal(done.status, 0, done.stderr);
  return JSON.parse(done.stdout);
};

test("a scenario reads one step per line and keeps JSON and spaces whole", () => {
  assert.deepEqual(parse('setting mouseShortcuts {"a b": ["mouse:middle"]}\n\nkey ctrl+shift+l\nclick 95,400 middle\ntype two words\n'), [
    ["setting", 'mouseShortcuts {"a b": ["mouse:middle"]}'],
    ["key", "ctrl+shift+l"],
    ["click", "95,400 middle"],
    ["type", "two words"],
  ]);
});

test("a scenario that can't run is refused before a runner starts, with its line", () => {
  assert.match(parse("wait 1\njump 3"), /^line 2: no step called jump/);
  assert.match(parse("click here"), /^line 1: click can't take 'here'/);
  assert.match(parse("click 1,2 side"), /click can't take/);
  assert.match(parse("control run {command: x}"), /^line 1: control needs JSON/);
  assert.match(parse("shot ../out"), /shot can't take/);
  assert.match(parse("wait 100\nwait 100"), /keep it under 180 s/);
  assert.match(parse("setting theme 1"), /no steps to film/);
});

test("the Windows driver runs every step the script accepts, and no other", () => {
  const block = driver.slice(driver.indexOf("switch ($verb) {"), driver.indexOf("default { throw"));
  const handled = [...block.matchAll(/^\s+"([a-z]+)" \{/gm)].map(([, verb]) => verb).sort();
  assert.deepEqual(handled, parse());
});

test("each side runs the engine its own commit pins, read before the engine is fetched", () => {
  const pinned = workflow.indexOf("contents/scripts/windows/engine/prebuilt.json?ref=$($build.sha)");
  assert.ok(pinned > 0 && pinned < workflow.indexOf("fetch-engine.ps1 -Cpu"));
});

test("help names every step", () => {
  const help = spawnSync("python3", [script, "--help"], { encoding: "utf8" }).stdout;
  for (const verb of parse()) assert.match(help, new RegExp(`\\b${verb}\\b`), verb);
});
