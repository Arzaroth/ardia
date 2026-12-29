import assert from "node:assert/strict";
import { globSync } from "node:fs";
import { test } from "node:test";
import { production, read, root } from "../../../scripts/lib/gpui-source.mjs";

const TAKES_EXACT_TEXT = /https?:|example\.com|##|phrase|setup_code|hex|FIND_PLACEHOLDER|REPLACE_PLACEHOLDER/i;

test("a field for an address, a code, a filter or Find on Page is made with TextInput::exact, so macOS text replacements never change it (#10662)", () => {
  const made = globSync("crates/ui/src/**/*.rs", { cwd: root })
    .filter((path) => !/\/tests\//.test(path))
    .flatMap((path) => [...production(read(path)).matchAll(/TextInput::(new|exact)\(\s*("[^"]*"|[^,]+),/g)].map(([, how, placeholder]) => ({ path, how, placeholder })));
  assert.ok(made.length > 30, `only ${made.length} text fields were found`);
  const loose = made.filter(({ path, how, placeholder }) =>
    how === "new" && (TAKES_EXACT_TEXT.test(placeholder) || path.endsWith("/sync_sheets/storage.rs"))
  );
  assert.deepEqual(loose, [], "make these with TextInput::exact");
  assert.ok(made.some(({ how }) => how === "exact"));
});
