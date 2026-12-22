import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const DOCS = "apps/docs/docs/privacy.mdx";
const SITE = "apps/site/src/pages/privacy.astro";
const SETUP = "crates/ardia-ui/src/onboarding/mod.rs";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");

const SAYS_ON = [
  /\bturned on when you finish setup\b/i,
  /\bfinishing setup turns (?:these|them|sharing) on\b/i,
  /\bon by default after first setup\b/i,
  /\bturn sharing on when you finish setup\b/i,
];
const SAYS_OFF = [
  /\b(?:crash reports|usage stats|sharing)\b[^.]*\boff (?:unless|until) you turn (?:them|it|these|sharing) on\b/i,
  /\b(?:crash reports|usage stats|sharing)\b[^.]*\boff by default\b/i,
  /\b(?:crash reports|usage stats|sharing)\b[^.]*\bonly if you (?:turn (?:them|it|sharing) on|opt in)\b/i,
  /\basks? (?:you )?(?:during|in) setup\b/i,
];

function sharingDefault(page) {
  const text = page.replace(/<[^>]+>|\*\*/g, "").replace(/\s+/g, " ");
  const said = [[SAYS_ON, "on"], [SAYS_OFF, "off"]].filter(([phrases]) => phrases.some((phrase) => phrase.test(text)));
  return said.map(([, name]) => name).join(" and ") || "nothing";
}

const setupDefault = (code) => (/\.set_sharing\(\s*true,\s*ardia_telemetry::SharingSource::Onboarding\b/.test(code) ? "on" : "off");

test("the docs page, ardia.dev/privacy and setup agree on whether sharing starts on", () => {
  const said = { [DOCS]: sharingDefault(read(DOCS)), [SITE]: sharingDefault(read(SITE)) };
  const setup = setupDefault(read(SETUP));
  assert.deepEqual(said, { [DOCS]: setup, [SITE]: setup }, `setup leaves sharing ${setup}, so both pages must say so and nothing else`);
});

test("a page that says the opposite, both or nothing is caught", () => {
  assert.equal(sharingDefault("Crash reports are **off unless you turn them on**."), "off");
  assert.equal(sharingDefault("Ardia asks during\n  setup whether you'd like to help."), "off");
  assert.equal(sharingDefault("They are <strong>on by default after first setup</strong>."), "on");
  assert.equal(sharingDefault("Turned on when you finish setup. Ardia asks during setup."), "on and off");
  assert.equal(sharingDefault("The phone apps send us nothing unless you turn on sharing."), "nothing");
  assert.equal(sharingDefault("Sharing is explained below. AI is a plugin, off until you turn it on."), "nothing");
  assert.equal(setupDefault("self.host.set_sharing(false, ardia_telemetry::SharingSource::Onboarding, None);"), "off");
});
