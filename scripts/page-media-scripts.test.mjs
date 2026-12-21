import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import { CHROMIUM_MISSING, launchChromium } from "./lib/test-chromium.mjs";

const SCRIPTS = "packages/phone/ios/ArdiaKit/Sources/ArdiaShared/Scripts/PageMedia/";
const ANDROID = "packages/phone/android/src/main/java/com/ardia/browser/";
const read = (path) => readFileSync(fileURLToPath(new URL(`../${path}`, import.meta.url)), "utf8");
const constant = (path, name) =>
  new RegExp(`const val ${name} = (.+)`).exec(read(ANDROID + path))[1].split(" + ").map((part) => (/^[A-Z]/.test(part) ? constant(path, part) : part.replace(/^"|"$/g, ""))).join("");
const PREFIX = constant("PageMediaScript.kt", "PREFIX");
const PLACEHOLDER = {
  "$PREFIX": PREFIX,
  "${PageSound.PAUSE_MESSAGE}": constant("PageSound.kt", "PAUSE_MESSAGE"),
  "${PageMediaDocument.REFRESH}": constant("PageMediaDocument.kt", "REFRESH"),
};
const androidTransport = Object.entries(PLACEHOLDER).reduce(
  (text, [name, value]) => text.replaceAll(name, () => value),
  /val transport: String = """\n([\s\S]*?)\n""".trim\(\)/.exec(read(`${ANDROID}PageMediaScript.kt`))[1],
);
const pageMediaScript = (keepsPlaying) =>
  read(`${SCRIPTS}ardia-page-media.js`)
    .replaceAll("__ARDIA_MEDIA_CONTROLS__", () => read(`${SCRIPTS}ardia-page-media-controls.js`))
    .replaceAll("__ARDIA_MEDIA_TRANSPORT__", () => androidTransport)
    .replaceAll("__ARDIA_MEDIA_KEEPS_PLAYING__", String(keepsPlaying))
    .replaceAll("__ARDIA_MEDIA_PAUSED_HOLD_MS__", constant("SoundHold.kt", "GRACE_MILLIS").replace(/[_L]/g, ""));

const PAGE = `<!doctype html><audio id="a"></audio><audio id="b" data-duration="9"></audio><audio id="beep" data-duration="1"></audio><script>
window.seen = [];
document.addEventListener("visibilitychange", () => window.seen.push(document.visibilityState));
</script>`;

function hostPage(prefix) {
  const listeners = [];
  window.posted = [];
  window.ardiaPage = {
    postMessage: (text) => window.posted.push(JSON.parse(text.slice(prefix.length))),
    addEventListener: (_, listener) => listeners.push(listener),
  };
  let answers = 0;
  window.order = (order) => {
    const answer = (answers += 1);
    listeners.forEach((listener) => listener({ data: prefix + JSON.stringify({ ...order, answer }) }));
    return window.posted.find((message) => message.type === "answer" && message.answer === answer)?.value;
  };
  window.reallyHidden = false;
  Object.defineProperty(Document.prototype, "hidden", { configurable: true, enumerable: true, get: () => window.reallyHidden });
  Object.defineProperty(Document.prototype, "visibilityState", { configurable: true, enumerable: true, get: () => (window.reallyHidden ? "hidden" : "visible") });
  window.show = (visible) => {
    window.reallyHidden = !visible;
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
  };
  window.longTimers = [];
  const later = window.setTimeout;
  window.setTimeout = (run, delay, ...rest) => (Number(delay) >= 1000 ? (window.longTimers.push(run), 0) : later(run, delay, ...rest));
  const media = HTMLMediaElement.prototype;
  const states = new WeakMap();
  const state = (element) => states.get(element) ?? states.set(element, { paused: true, time: 0 }).get(element);
  Object.defineProperty(media, "paused", { configurable: true, get() { return state(this).paused; } });
  Object.defineProperty(media, "duration", { configurable: true, get() { return Number(this.dataset.duration || 8); } });
  Object.defineProperty(media, "currentTime", { configurable: true, get() { return state(this).time; }, set(value) { state(this).time = Math.min(Math.max(0, Number(value) || 0), 8); } });
  media.play = function () {
    if (this.dataset.refuse) return Promise.reject(new Error("refused"));
    state(this).paused = false;
    this.dispatchEvent(new Event("play"));
    this.dispatchEvent(new Event("playing"));
    return Promise.resolve();
  };
  media.pause = function () {
    if (state(this).paused) return;
    state(this).paused = true;
    this.dispatchEvent(new Event("pause"));
  };
}

describe("the page media scripts native Android ships", { skip: CHROMIUM_MISSING }, () => {
  let browser;
  before(async () => { browser = await launchChromium(); });
  after(() => browser?.close());

  async function open(t, { keepsPlaying = true } = {}) {
    const context = await browser.newContext();
    t.after(() => context.close());
    await context.route("**/*", (route) => (route.request().isNavigationRequest() ? route.fulfill({ contentType: "text/html", body: PAGE }) : route.abort()));
    const page = await context.newPage();
    await page.addInitScript(hostPage, PREFIX);
    await page.addInitScript(pageMediaScript(keepsPlaying));
    await page.goto("https://media.example.com/");
    const last = (type) => page.evaluate((wanted) => window.posted.findLast((message) => message.type === wanted), type);
    const token = (await last("hello")).token;
    return {
      page,
      token,
      hello: () => last("hello"),
      report: () => last("media"),
      left: () => page.evaluate(() => window.posted.filter((message) => message.type === "left").map((message) => message.outcome)),
      command: (name, fields = {}) => page.evaluate((order) => window.order(order), { token, name, ...fields }),
      play: (id) => page.evaluate((target) => document.getElementById(target).play(), id),
      pause: (id) => page.evaluate((target) => document.getElementById(target).pause(), id),
      isPaused: (id) => page.evaluate((target) => document.getElementById(target).paused, id),
      hide: () => page.evaluate(() => window.show(false)),
      sees: () => page.evaluate(() => [document.visibilityState, document.hidden, window.seen.length]),
      endHolds: () => page.evaluate(() => { const due = window.longTimers.splice(0); due.forEach((run) => run()); return due.length; }),
      reportsUntil: (matches) => page.waitForFunction(({ source }) => new Function("report", `return ${source}`)(window.posted.findLast((message) => message.type === "media") ?? {}), { source: matches }, { polling: 10, timeout: 5000 }),
    };
  }
  async function playing(t, options) {
    const site = await open(t, options);
    await site.play("a");
    await site.reportsUntil('report.state === "playing"');
    return site;
  }

  test("a playing element is reported with its media session, and only https artwork", async (t) => {
    const site = await open(t);
    await site.page.evaluate(() => {
      navigator.mediaSession.metadata = new MediaMetadata({ title: "Quiet song", artist: "Nobody", artwork: [{ src: "/art.png", sizes: "96x96" }, { src: "http://plain.example.com/a.png", sizes: "192x192" }] });
    });
    await site.play("a");
    await site.reportsUntil('report.state === "playing"');
    const { title, artist, artwork, duration, hasVideo } = await site.report();
    assert.deepEqual({ title, artist, artwork, duration, hasVideo }, { title: "Quiet song", artist: "Nobody", artwork: "https://media.example.com/art.png", duration: 8, hasVideo: false });
  });

  test("a command needs the frame's own token", async (t) => {
    const site = await playing(t);
    assert.equal(await site.command("pause", { token: "zzzzzzzzzz" }), 0);
    assert.equal(await site.isPaused("a"), false);
    assert.equal(await site.command("pause"), 1);
    assert.equal(await site.isPaused("a"), true);
    await site.reportsUntil('report.state === "paused"');
  });

  test("a skip moves by the asked seconds and stays inside the media", async (t) => {
    const site = await playing(t);
    const time = () => site.page.evaluate(() => document.getElementById("a").currentTime);
    await site.command("skip", { seconds: 15 });
    assert.equal(await time(), 7.75);
    await site.command("skip", { seconds: -30 });
    assert.equal(await time(), 0);
    assert.equal(await site.command("skip", { seconds: 31 }), 0);
  });

  test("a playing page keeps believing it is shown when Ardia leaves the screen", async (t) => {
    const site = await playing(t);
    await site.hide();
    assert.deepEqual(await site.sees(), ["visible", false, 0]);
    assert.deepEqual(await site.left(), ["held"]);
  });

  test("with background playback off the page sees that it is hidden", async (t) => {
    const site = await playing(t, { keepsPlaying: false });
    await site.hide();
    assert.deepEqual(await site.sees(), ["hidden", true, 1]);
    assert.deepEqual(await site.left(), []);
  });

  test("turning background playback off tells a held page that it is hidden", async (t) => {
    const site = await playing(t);
    await site.hide();
    await site.command("keepPlaying", { seconds: 0 });
    assert.deepEqual(await site.sees(), ["hidden", true, 1]);
  });

  test("a page takes the setting before it ever plays", async (t) => {
    for (const [keepsPlaying, seconds, sees] of [[true, 0, ["hidden", true, 1]], [false, 1, ["visible", false, 0]]]) {
      const site = await open(t, { keepsPlaying });
      await site.command("keepPlaying", { seconds });
      await site.play("a");
      await site.reportsUntil('report.state === "playing"');
      await site.hide();
      assert.deepEqual(await site.sees(), sees);
    }
  });

  test("a page restored from the back-forward cache says which setting it has", async (t) => {
    const site = await open(t);
    assert.equal((await site.hello()).keepsPlaying, true);
    await site.command("keepPlaying", { seconds: 0 });
    await site.page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true })));
    assert.equal((await site.hello()).keepsPlaying, false);
  });

  test("a refused play reports the paused state again", async (t) => {
    const site = await playing(t);
    await site.command("pause");
    await site.reportsUntil('report.state === "paused"');
    await site.page.evaluate(() => { document.getElementById("a").dataset.refuse = "1"; window.posted = []; });
    await site.command("play");
    await site.reportsUntil('report.state === "paused"');
  });

  test("a command with nothing to control answers no and reports again", async (t) => {
    const site = await open(t);
    assert.equal(await site.command("play"), 0);
    await site.reportsUntil('report.state === "none"');
  });

  test("a muted or short sound never takes the controls", async (t) => {
    const site = await playing(t);
    await site.page.evaluate(() => { document.getElementById("b").muted = true; });
    await site.play("b");
    await site.play("beep");
    await site.command("report");
    await site.page.waitForTimeout(100);
    const { state, duration } = await site.report();
    assert.deepEqual({ state, duration }, { state: "playing", duration: 8 });
  });

  test("when the newer sound pauses, the one still playing gets the controls back", async (t) => {
    const site = await playing(t);
    const { plays } = await site.report();
    await site.play("b");
    await site.reportsUntil("report.duration === 9");
    assert.equal((await site.report()).plays, plays + 1);
    await site.pause("b");
    await site.reportsUntil('report.duration === 8 && report.state === "playing"');
    assert.equal((await site.report()).plays, plays + 1);
    await site.hide();
    assert.deepEqual(await site.sees(), ["visible", false, 0]);
  });

  test("a held page that pauses is told it is hidden once the hold ends, unless it plays again", async (t) => {
    const site = await playing(t);
    await site.hide();
    await site.pause("a");
    await site.reportsUntil('report.state === "paused"');
    assert.deepEqual(await site.sees(), ["visible", false, 0]);
    await site.play("a");
    await site.reportsUntil('report.state === "playing"');
    assert.ok((await site.endHolds()) > 0);
    assert.deepEqual(await site.sees(), ["visible", false, 0]);
    await site.pause("a");
    await site.reportsUntil('report.state === "paused"');
    assert.ok((await site.endHolds()) > 0);
    assert.deepEqual(await site.sees(), ["hidden", true, 1]);
  });

  test("leaving pauses every playing element, including one never reported", async (t) => {
    const site = await playing(t, { keepsPlaying: false });
    await site.play("beep");
    assert.equal(await site.command("depart", { seconds: 0, stamp: 1 }), 2);
    assert.deepEqual([await site.isPaused("a"), await site.isPaused("beep")], [true, true]);
  });

  test("leaving spares the picked element only when asked", async (t) => {
    const site = await playing(t, { keepsPlaying: false });
    await site.play("beep");
    assert.equal(await site.command("depart", { seconds: 1, stamp: 1 }), 1);
    assert.deepEqual([await site.isPaused("a"), await site.isPaused("beep")], [false, true]);
  });

  test("a page can't replace the bridge or post through a second copy of the script", async (t) => {
    const site = await playing(t);
    const refused = await site.page.evaluate((script) => {
      window.posted = [];
      (0, eval)(script);
      return [Reflect.defineProperty(window, "__ardiaMediaBridge", { value: false }), window.posted.length];
    }, pageMediaScript(true));
    assert.deepEqual(refused, [false, 0]);
  });
});
