import assert from "node:assert/strict";
import { test } from "node:test";
import { CHECKS, FIXTURE, ORDERS, heard, parseArgs, report, sessionEnv, spoken, verdict } from "./orca-check.mjs";
import { RUN_MARKER } from "./smoke-gpui.mjs";

const LOG = `10:00:00.100000 - SPEECH OUTPUT: 'Screen reader on.' {'established': False, 'rate': 50}
10:00:00.200000 - SPEECH: Speak ['Harbor timetable', 'heading level 1']
10:00:01.300000 - SPEECH OUTPUT: 'Harbor timetable' {'established': False}
10:00:01.400000 - SPEECH OUTPUT: 'heading level 1' ACSS({'rate': 50})
10:00:02.000000 - SPEECH OUTPUT: 'the ship's bell'
`;

test("parseArgs takes one package and known orders, all of them by default", () => {
  assert.deepEqual(parseArgs(["--app", "d", "--out", "o"]).orders, Object.keys(ORDERS));
  assert.deepEqual(parseArgs(["--package", "p", "--no-sandbox", "--out", "o", "--order", "ardia-first"]).orders, ["ardia-first"]);
  for (const argv of [["--out", "o"], ["--app", "d"], ["--app", "d", "--package", "p", "--out", "o"], ["--app", "d", "--out", "o", "--order", "toString"], ["--app", "--out", "o"]]) {
    assert.throws(() => parseArgs(argv), Error, argv.join(" "));
  }
});

test("spoken reads only what Orca said, with quotes inside it and any voice after it", () => {
  assert.deepEqual(spoken(LOG), ["Screen reader on.", "Harbor timetable", "heading level 1", "the ship's bell"]);
});

test("heard keeps the name and the role apart", () => {
  assert.deepEqual(heard(spoken(LOG), CHECKS["page-heading"]), { name: true, role: true });
  assert.deepEqual(heard(["Harbor timetable"], CHECKS["page-heading"]), { name: true, role: false });
  assert.deepEqual(heard(["heading level 1"], CHECKS["page-heading"]), { name: false, role: false });
  assert.deepEqual(heard(["Search or enter address", "entry"], CHECKS["address-field"]), { name: true, role: true });
  assert.deepEqual(heard(["New Tab frame."], CHECKS["toolbar-tab"]), { name: false, role: false });
  assert.deepEqual(heard(["Hide Tabs (Ctrl+S) push button."], CHECKS["toolbar-button"]), { name: true, role: true });
});

test("the page's title never says what a check listens for", () => {
  const title = /<title>(.*)<\/title>/.exec(FIXTURE)[1];
  for (const [id, { label }] of Object.entries(CHECKS)) assert.doesNotMatch(title, label, id);
});

test("only a check without an open issue can fail the run, and a fixed one asks for its gap to go", () => {
  const silent = { name: true, role: false, said: [], log: ["why"] };
  assert.equal(verdict("orca-first", "page-link", silent), "FAIL");
  assert.equal(verdict("ardia-first", "page-link", silent), "GAP  #13606");
  assert.equal(verdict("orca-first", "page-link", { name: true, role: true }), "PASS");
  assert.equal(verdict("orca-first", "toolbar-tab", { name: true, role: true }), "FIXED #13607, remove its gap");
  for (const { gaps } of Object.values(ORDERS)) for (const id of Object.keys(gaps)) assert.ok(id in CHECKS, id);
  const lines = report({ order: "orca-first", seconds: 1, error: "Orca exited", checks: { "page-link": silent } });
  assert.deepEqual(lines.filter((line) => line.startsWith("FAIL")).length, 2);
});

test("sessionEnv leaves nothing that turns accessibility on or reaches the caller's session", () => {
  const env = sessionEnv({ scratch: "/s", marker: "m", base: { PATH: "/bin", QT_ACCESSIBILITY: "1", GNOME_ACCESSIBILITY: "1", AT_SPI_BUS_ADDRESS: "unix:x", DBUS_SESSION_BUS_ADDRESS: "unix:y", DISPLAY: ":0" } });
  for (const name of ["QT_ACCESSIBILITY", "GNOME_ACCESSIBILITY", "AT_SPI_BUS_ADDRESS", "DBUS_SESSION_BUS_ADDRESS", "DISPLAY"]) assert.equal(name in env, false, name);
  assert.deepEqual([env.HOME, env.ARDIA_DATA_DIR, env[RUN_MARKER], env.PATH], ["/s/home", "/s/data", "m", "/bin"]);
});
