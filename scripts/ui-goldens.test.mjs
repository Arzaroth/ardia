import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { acceptFrom, changedImages, reviewPage } from "./ui-goldens.mjs";

function scratch(t, folder, files) {
  const root = mkdtempSync(join(tmpdir(), "ui-goldens-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, folder));
  for (const file of files) writeFileSync(join(root, folder, file), file);
  return root;
}

test("the review page shows before, after and diff, and marks a new image", (t) => {
  const root = scratch(t, "out", ["a.after.png", "a.before.png", "a.diff.png", "b.after.png", "notes.txt"]);
  const images = changedImages(join(root, "out"));
  assert.deepEqual(images, [
    { name: "a", isNew: false, hasDiff: true },
    { name: "b", isNew: true, hasDiff: false },
  ]);
  const page = reviewPage(images);
  for (const shown of ["2 changed", "a.before.png", "a.after.png", "a.diff.png", "b (new)", "b.after.png"]) assert.ok(page.includes(shown), shown);
  assert.ok(!page.includes("b.before.png"));
});

test("accepting an artifact replaces only that OS's references", (t) => {
  const root = scratch(t, "ui-goldens-linux", ["a.after.png", "a.before.png", "a.diff.png"]);
  assert.deepEqual(acceptFrom(join(root, "ui-goldens-linux"), root), ["crates/ardia-ui/tests/shots/goldens/linux/a.png"]);
  assert.equal(readFileSync(join(root, "crates/ardia-ui/tests/shots/goldens/linux/a.png"), "utf8"), "a.after.png");
  assert.ok(!existsSync(join(root, "crates/ardia-ui/tests/shots/goldens/macos")));
});

test("a folder that names no OS, or holds no images, is refused", (t) => {
  const root = scratch(t, "ui-goldens-macos", []);
  mkdirSync(join(root, "downloads"));
  assert.throws(() => acceptFrom(join(root, "downloads"), root), /name the folder/);
  assert.throws(() => acceptFrom(join(root, "ui-goldens-macos"), root), /no after images/);
});
