import assert from "node:assert/strict";
import { test } from "node:test";
import { CHECKS, DEFAULT_ORDERS, FIXTURE, ORDERS, clues, excerpt, heard, parseArgs, runFailed, sessionEnv, spoken, tally } from "./orca-check.mjs";
import { RUN_MARKER } from "./smoke-gpui.mjs";

const LOG = `10:00:00.100000 - SPEECH OUTPUT: 'Screen reader on.' {'established': False, 'rate': 50}
10:00:00.200000 - SPEECH: Speak ['Harbor timetable', 'heading level 1']
10:00:01.300000 - SPEECH OUTPUT: 'Harbor timetable' {'established': False}
10:00:01.400000 - SPEECH OUTPUT: 'heading level 1' ACSS({'rate': 50})
10:00:02.000000 - SPEECH OUTPUT: 'the ship's bell'
10:00:03.000000 - FOCUS MANAGER: These windows all claim to be active: a b
10:00:04.000000 - EVENT MANAGER: window:activate for a
`;

test("parseArgs takes one package, known orders and a sane repeat count", () => {
  assert.deepEqual(parseArgs(["--app", "d", "--out", "o"]).orders, DEFAULT_ORDERS);
  assert.deepEqual(parseArgs(["--package", "p", "--out", "o", "--order", "ardia-first", "--repeat", "5"]).orders, ["ardia-first"]);
  for (const argv of [["--out", "o"], ["--app", "d"], ["--app", "d", "--package", "p", "--out", "o"], ["--app", "d", "--out", "o", "--order", "toString"], ["--app", "d", "--out", "o", "--repeat", "0"], ["--app", "--out", "o"]]) {
    assert.throws(() => parseArgs(argv), Error, argv.join(" "));
  }
});

test("spoken reads only what Orca said, with quotes inside it and any voice after it", () => {
  assert.deepEqual(spoken(LOG).map(({ text }) => text), ["Screen reader on.", "Harbor timetable", "heading level 1", "the ship's bell"]);
  assert.equal(spoken(LOG)[1].at, "10:00:01.300000");
});

test("heard keeps the name and the role apart", () => {
  const say = (...lines) => lines.map((text) => ({ at: "", text }));
  assert.deepEqual(heard(spoken(LOG), CHECKS["page-heading"]), { label: true, role: true });
  assert.deepEqual(heard(say("Harbor timetable"), CHECKS["page-heading"]), { label: true, role: false });
  assert.deepEqual(heard(say("heading level 1"), CHECKS["page-heading"]), { label: false, role: false });
  assert.deepEqual(heard(say("Read the tide notes link."), CHECKS["page-link"]), { label: true, role: true });
  assert.deepEqual(heard(say("Search or enter address", "entry"), CHECKS["address-field"]), { label: true, role: true });
  assert.deepEqual(heard(say("Extensions"), CHECKS["toolbar-tab"]), { label: true, role: false });
  assert.deepEqual(heard(say("New Tab frame."), CHECKS["toolbar-tab"]), { label: false, role: false });
  assert.deepEqual(heard(say("Hide Tabs push button"), CHECKS["toolbar-button"]), { label: true, role: true });
});

test("the page's title never says what a check listens for", () => {
  const title = /<title>(.*)<\/title>/.exec(FIXTURE)[1];
  for (const [id, { label }] of Object.entries(CHECKS)) assert.doesNotMatch(title, label, id);
});

test("clues and excerpt keep the lines that name the layer", () => {
  assert.equal(clues(LOG).severalActiveWindows, 1);
  assert.equal(clues(LOG).windowActivations, 1);
  assert.equal(excerpt(LOG).length, 6);
  assert.equal(excerpt(LOG, 2).length, 2);
});

test("sessionEnv leaves nothing that turns accessibility on or reaches the caller's session", () => {
  const env = sessionEnv({ scratch: "/s", marker: "m", base: { PATH: "/bin", QT_ACCESSIBILITY: "1", GNOME_ACCESSIBILITY: "1", AT_SPI_BUS_ADDRESS: "unix:x", DBUS_SESSION_BUS_ADDRESS: "unix:y", DISPLAY: ":0" } });
  for (const name of ["QT_ACCESSIBILITY", "GNOME_ACCESSIBILITY", "AT_SPI_BUS_ADDRESS", "DBUS_SESSION_BUS_ADDRESS", "DISPLAY"]) assert.equal(name in env, false, name);
  assert.deepEqual([env.HOME, env.ARDIA_DATA_DIR, env[RUN_MARKER], env.PATH], ["/s/home", "/s/data", "m", "/bin"]);
});

test("only the Orca-first order can fail the run, and forced pages never count", () => {
  const all = Object.fromEntries(Object.keys(CHECKS).map((id) => [id, { label: true, role: true }]));
  assert.equal(runFailed({ order: "orca-first", checks: all }), false);
  assert.equal(runFailed({ order: "orca-first", checks: { ...all, "page-link": { label: true, role: false } } }), true);
  assert.equal(runFailed({ order: "orca-first", checks: all, error: "x" }), true);
  assert.equal(runFailed({ order: "ardia-first", checks: {} }), false);
  assert.deepEqual(Object.keys(ORDERS).filter((order) => ORDERS[order].gates), ["orca-first"]);
  assert.equal(DEFAULT_ORDERS.some((order) => ORDERS[order].forced), false);
});

test("tally counts names and roles over the runs", () => {
  const row = tally([{ order: "orca-first", ms: 1234, checks: { "page-link": { label: true, role: false } } }, { order: "orca-first", ms: 2000, checks: {} }])["orca-first"];
  assert.deepEqual([row.runs, row.seconds, row.checks["page-link"], row.checks["page-heading"]], [2, [1.2, 2], { label: 1, role: 0 }, { label: 0, role: 0 }]);
});
