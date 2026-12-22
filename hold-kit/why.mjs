import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const js = process.argv[2];
const edit = (file, pairs) => { const path = join(js, file); let text = readFileSync(path, "utf8"); for (const [from, to] of pairs) { if (text.split(from).length !== 2) throw new Error(`${file}: not exactly one ${from}`); text = text.replace(from, () => to); } writeFileSync(path, text); };
edit("start.js", [["    µb.compiledFormatChanged = true;\n    µb.selfieManager.destroy();\n", ""]]);
edit("static-net-filtering.js", [
  ["    if ( selfie[1] !== 0 ) { return false; }\n", "    (globalThis.hkWhy ??= []).push(`lost link mark ${selfie[1]}`);\n    if ( selfie[1] !== 0 ) { return false; }\n"],
  ["    if ( results.every(v => v === true) === false ) { return false; }\n", "    (globalThis.hkWhy ??= []).push(`parts ${results}`);\n    if ( results.every(v => v === true) === false ) { return false; }\n    globalThis.hkWhy.push(`version ${selfie.version} wanted ${this.selfieVersion}`);\n"],
  ["    if ( validFilterBuckets(this.bitsToBucket) === false ) { return false; }\n", "    const hkFrom = performance.now(), hkFine = validFilterBuckets(this.bitsToBucket);\n    globalThis.hkWhy.push(`links intact ${hkFine} in ${Math.round(performance.now() - hkFrom)} ms`);\n    if ( hkFine === false ) { return false; }\n"],
]);
console.log("the copy keeps the engine and says why it's refused");
