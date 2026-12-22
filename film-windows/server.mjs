import { createServer } from "node:http";
import { writeFileSync } from "node:fs";

const out = process.argv[2];
const link = "position:absolute;width:150px;height:34px;line-height:34px;text-align:center;background:#1452cc;color:#fff;font:600 14px/34px Segoe UI;border-radius:6px;text-decoration:none";
const top = `<!doctype html><meta charset=utf-8><title>Peek start point</title>
<style>body{margin:0;background:#fff;font:14px Segoe UI;height:100vh;position:relative;overflow:hidden}#f{position:absolute;right:30px;bottom:40px;width:300px;height:170px;border:3px solid #c2410c;box-sizing:border-box}#m{position:absolute;pointer-events:none;width:0;height:0;display:none}#m:before,#m:after{content:"";position:absolute;background:#e11d48}#m:before{left:-30px;top:-1px;width:60px;height:2px}#m:after{left:-1px;top:-30px;width:2px;height:60px}#t{position:absolute;left:20px;bottom:10px;color:#333}</style>
<a id=plain href=/peeked?from=plain style="${link};left:30px;top:30px">Normal link</a>
<iframe id=f src=/frame></iframe><div id=m></div><div id=t></div>
<script>
let origin = null, inner = null, last = null;
const box = (r) => [r.left, r.top, r.width, r.height].map(Math.round);
const send = () => {
  const f = document.getElementById("f").getBoundingClientRect(), p = document.getElementById("plain").getBoundingClientRect();
  const frame = [f.left + 3, f.top + 3];
  const mid = (r, by) => [Math.round(by[0] + r.left + r.width / 2), Math.round(by[1] + r.top + r.height / 2)];
  fetch("/report", { method: "POST", body: JSON.stringify({ at: Date.now(), ratio: devicePixelRatio, origin, page: [innerWidth, innerHeight], frame: box(f), plain: mid(p, [0, 0]), framed: inner && mid(inner, frame), last }) });
};
const moved = (e, by) => { const next = [e.screenX - e.clientX - by[0], e.screenY - e.clientY - by[1]].map(Math.round); origin = next; send(); };
const pressed = (x, y, where) => { last = { where, x: Math.round(x), y: Math.round(y) }; m.style.cssText = "display:block;left:" + x + "px;top:" + y + "px"; t.textContent = "Clicked " + where + " at " + last.x + "," + last.y + " on the page"; send(); };
const m = document.getElementById("m"), t = document.getElementById("t");
addEventListener("mousemove", (e) => moved(e, [0, 0]));
addEventListener("mousedown", (e) => pressed(e.clientX, e.clientY, "the normal link"));
addEventListener("resize", () => { origin = null; send(); });
addEventListener("message", (e) => {
  if (e.origin !== location.origin) return;
  const f = document.getElementById("f").getBoundingClientRect(), by = [f.left + 3, f.top + 3];
  if (e.data.link) { inner = e.data.link; send(); }
  if (e.data.move) moved(e.data.move, by);
  if (e.data.down) pressed(by[0] + e.data.down[0], by[1] + e.data.down[1], "the framed link");
});
</script>`;
const frame = `<!doctype html><meta charset=utf-8><style>body{margin:0;background:#fff7ed}</style>
<a id=l href=/peeked?from=framed style="${link};left:110px;top:100px">Framed link</a>
<script>
const tell = (data) => parent.postMessage(data, location.origin);
const r = document.getElementById("l").getBoundingClientRect();
tell({ link: { left: r.left, top: r.top, width: r.width, height: r.height } });
addEventListener("mousemove", (e) => tell({ move: { screenX: e.screenX, screenY: e.screenY, clientX: e.clientX, clientY: e.clientY } }));
addEventListener("mousedown", (e) => tell({ down: [e.clientX, e.clientY] }));
</script>`;
const peeked = `<!doctype html><meta charset=utf-8><title>Peeked</title><body style="margin:0;background:#15803d;color:#fff;font:600 28px Segoe UI;display:grid;place-items:center;height:100vh">Peeked page`;

createServer((request, response) => {
  if (request.url === "/report") {
    let body = "";
    request.on("data", (part) => (body += part));
    request.on("end", () => { writeFileSync(out, body); response.end(); });
    return;
  }
  response.setHeader("content-type", "text/html; charset=utf-8");
  response.end(request.url.startsWith("/peeked") ? peeked : request.url === "/frame" ? frame : top);
}).listen(8137, "127.0.0.1");
