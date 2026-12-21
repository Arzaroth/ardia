import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

test("relay retention disclosure distinguishes disconnecting from deleting data", () => {
  const policy = readFileSync(new URL("../src/pages/privacy.astro", import.meta.url), "utf8").replace(/\s+/g, " ");
  const retention = policy.split("<h2>How long we keep it</h2>")[1].split("<h2>")[0];
  assert.match(retention, /relay.*indefinitely/i);
  assert.match(retention, /stopping sync does not delete/i);
  assert.doesNotMatch(retention, /365 days|deleted immediately|Delete Sync Data/i);
});
