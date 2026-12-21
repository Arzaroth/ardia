import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../../../", import.meta.url));
const read = (path) => readFileSync(join(ROOT, path), "utf8");
const HOOK = "g_ardia_external_protocol_dialog";
const WINDOWS = "scripts/windows/engine/src/ardia/win";
const refused = JSON.parse(read("engine/desktop-unsupported-ops.json"));

const sources = readdirSync(join(ROOT, WINDOWS), { recursive: true })
  .map(String)
  .filter((name) => name.endsWith(".cc"))
  .map((name) => ({ name, text: read(`${WINDOWS}/${name}`) }));

const takesOverAppLinks = (files) => {
  const installers = files.flatMap(({ text }) =>
    [...text.matchAll(/^void (\w+)\(\) \{\n([\s\S]*?)^\}/gm)]
      .filter(([, , body]) => body.includes(`${HOOK} = &`))
      .map(([, name]) => name),
  );
  const assignments = files.flatMap(({ text }) => text.split(`${HOOK} = &`).slice(1)).length;
  assert.equal(assignments, installers.length, `every ${HOOK} assignment sits in a named installer`);
  return installers.some((name) => files.some(({ text }) => new RegExp(`^\\s+(?:\\w+::)*${name}\\(\\);`, "m").test(text)));
};

test("Windows leaves app links to Chromium's prompt until the app can answer one", () => {
  const canAnswer = !("engine.resolveExternalApp" in refused.windows);
  assert.ok(
    canAnswer || !takesOverAppLinks(sources),
    `Windows installs ${HOOK} while engine.resolveExternalApp is refused, so an app link's click is swallowed`,
  );
});

test("the check sees an installed hook", () => {
  const installer = { name: "a.cc", text: `void InstallAsks() {\n  ${HOOK} = &AskApp;\n}\n` };
  assert.equal(takesOverAppLinks([installer]), false);
  assert.equal(takesOverAppLinks([installer, { name: "b.cc", text: "void Start() {\n  InstallAsks();\n}\n" }]), true);
});

test("Chromium asks before an app link opens whenever no host takes the ask", () => {
  const patch = read("engine/patches/chromium-page-prompt-hooks.patch");
  assert.match(patch, new RegExp(`\\+bool \\(\\*${HOOK}\\)\\([^;]*\\) = nullptr;`));
  assert.match(patch, new RegExp(`\\+  if \\(!delegate && ${HOOK} &&\\n\\+      ${HOOK}\\(`));
});

test("Linux hands back asks from tabs its web UI doesn't show", () => {
  const linux = read("engine/ardiacore-linux/src/ardia/linux/ac_linux_external_apps.cc");
  const ask = linux.slice(linux.indexOf("bool AskHost("));
  const canAnswer = !("engine.resolveExternalApp" in refused.linux);
  assert.ok(canAnswer || /\{\n\s+if \(!contents \|\| !TabFor\(contents\)\.window\) return false;/.test(ask));
});
