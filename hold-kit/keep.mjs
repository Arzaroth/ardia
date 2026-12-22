import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const js = process.argv[2];
const change = (file, from, to) => { const path = join(js, file), text = readFileSync(path, "utf8"); if (text.split(from).length !== 2) throw new Error(`${file}: not exactly one ${from}`); writeFileSync(path, text.replace(from, () => to)); };
change("start.js", "    µb.compiledFormatChanged = true;\n    µb.selfieManager.destroy();\n", "    µb.ardiaOwnAgain = true;\n    µb.selfieManager.destroy();\n");
change("storage.js", "        this.compiledFormatChanged === false &&\n", "        this.compiledFormatChanged === false &&\n        (µb.ardiaOwnAgain !== true || assetKey !== this.userFiltersPath) &&\n");
change("resources/set-constant.js", "    if ( chain === '' ) { return; }\n    const safe = safeSelf();\n    const logPrefix = safe.makeLogPrefix('set-constant', chain, rawValue);\n", "    if ( chain === '' ) { return; }\n    self.hkNew = 1;\n    const safe = safeSelf();\n    const logPrefix = safe.makeLogPrefix('set-constant', chain, rawValue);\n");
console.log("the copy keeps compiled lists");
