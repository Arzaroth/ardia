import { test } from "node:test";
import assert from "node:assert/strict";
import { appBuildSql, CRASHED_VERSION_SQL, crashedVersionSql, versionsOfBuilds } from "./crash-version.ts";

const BUILD = "a12873d9-0b4f-311a-8f79-151809b3966a";

test("a crash counts for the version its build ID belongs to, and for its label only when the build isn't known", () => {
  assert.equal(crashedVersionSql(new Map()), CRASHED_VERSION_SQL);
  const sql = crashedVersionSql(versionsOfBuilds([[BUILD, "0.2.52-nightly.5"]]));
  assert.equal(sql, `transform(${appBuildSql("crash_images")}, ['${BUILD}'], ['0.2.52-nightly.5'], ${CRASHED_VERSION_SQL})`);
  assert.match(sql, /= 'Ardia'/, "an engine's build ID is shared by several versions");
});

test("only build IDs and versions ever reach the query", () => {
  const rows = [[BUILD, "0.2.52' OR 1"], ["x'); DROP", "0.2.52"], ["", "0.2.52"], [BUILD.toUpperCase(), "0.2.52"], [null, null], []];
  assert.equal(versionsOfBuilds(rows).size, 0);
});
