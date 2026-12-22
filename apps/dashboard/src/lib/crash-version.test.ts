import { test } from "node:test";
import assert from "node:assert/strict";
import { appBuildSql, CRASHED_VERSION_SQL, crashedVersionSql, versionsOfBuilds, versionThatRan } from "./crash-version.ts";

const BUILD = "a12873d9-0b4f-311a-8f79-151809b3966a";

test("a crash counts for the version its build ID belongs to, and for its label only when the build isn't known", () => {
  assert.equal(crashedVersionSql(new Map()), CRASHED_VERSION_SQL);
  const sql = crashedVersionSql(versionsOfBuilds([[BUILD, "0.2.52-nightly.5"]]));
  assert.equal(sql, `transform(${appBuildSql("crash_images")}, ['${BUILD}'], ['0.2.52-nightly.5'], ${CRASHED_VERSION_SQL})`);
  assert.match(sql, /= 'Ardia'/, "an engine's build ID is shared by several versions");
});

test("the same builds make the same query in any order, so a cached answer is found again", () => {
  const rows = [[BUILD, "0.2.52-nightly.5"], [BUILD.replace("a", "b"), "0.2.52"], [BUILD.replace("a", "0"), "0.2.51"]];
  const [there, back] = [rows, [...rows].reverse()].map((order) => crashedVersionSql(versionsOfBuilds(order)));
  assert.equal(there, back);
});

test("only build IDs and versions ever reach the query", () => {
  const rows = [[BUILD, "0.2.52' OR 1"], ["x'); DROP", "0.2.52"], ["", "0.2.52"], [BUILD.toUpperCase(), "0.2.52"], [null, null], []];
  assert.equal(versionsOfBuilds(rows).size, 0);
});

test("Errors shows the version that ran, and what the report said only when it differs", () => {
  const builds = versionsOfBuilds([[BUILD, "0.2.52-nightly.5"]]);
  const images = (name: string, uuid: string) => JSON.stringify([{ name: "Chromium Framework", uuid: "4c4c44d1-5555-3144-a120-ad46605aee33" }, { name, uuid }]);
  assert.deepEqual(versionThatRan(builds, images("Ardia", BUILD), "0.2.53-nightly.3"), { version: "0.2.52-nightly.5", reported: "0.2.53-nightly.3" });
  assert.deepEqual(versionThatRan(builds, images("Ardia", BUILD), "0.2.52-nightly.5"), { version: "0.2.52-nightly.5", reported: "" });
  for (const unmatched of [images("Chromium Framework", BUILD), images("Ardia", BUILD.replace("a", "b")), "", "broken"]) assert.deepEqual(versionThatRan(builds, unmatched, "0.2.51"), { version: "0.2.51", reported: "" });
});
