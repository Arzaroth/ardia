import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const js = process.argv[2];
const edit = (file, pairs) => { const path = join(js, file); let text = readFileSync(path, "utf8"); for (const [from, to] of pairs) { if (text.split(from).length !== 2) throw new Error(`${file}: not exactly one ${from}`); text = text.replace(from, () => to); } writeFileSync(path, text); };
const add = "(globalThis.hkSteps ??= [])";
edit("storage.js", [
  ["    const compiledContent = this.compileFilters(rawDetails.content, {\n        assetKey,\n        trustedSource: this.isTrustedList(assetKey),\n    });\n", `    const hkFrom = Date.now();\n    const compiledContent = this.compileFilters(rawDetails.content, {\n        assetKey,\n        trustedSource: this.isTrustedList(assetKey),\n    });\n    ${add}.push(['compile', hkFrom, Date.now(), assetKey]);\n`],
  ["        µb.applyCompiledFilters(compiled, assetKey === µb.userFiltersPath);\n", `        const hkFrom = Date.now();\n        µb.applyCompiledFilters(compiled, assetKey === µb.userFiltersPath);\n        ${add}.push(['build', hkFrom, Date.now(), assetKey]);\n`],
  ["        staticNetFilteringEngine.freeze();\n        staticExtFilteringEngine.freeze();\n        redirectEngine.freeze();\n", `        const hkFrom = Date.now();\n        staticNetFilteringEngine.freeze();\n        staticExtFilteringEngine.freeze();\n        redirectEngine.freeze();\n        ${add}.push(['finish', hkFrom, Date.now()]);\n`],
  ["    const create = async function() {\n", `    const create = async function() {\n        const hkFrom = Date.now();\n        setTimeout(( ) => { ${add}.push(['save, first part', hkFrom, Date.now()]); }, 0);\n`],
  ["        ubolog('Filtering engine selfie created');\n", `        ${add}.push(['save, all', hkFrom, Date.now()]);\n        ubolog('Filtering engine selfie created');\n`],
]);
edit("start.js", [["    µb.readyToFilter = true;\n", `    µb.readyToFilter = true;\n    ${add}.push(['can block', Date.now(), Date.now()]);\n`], ["    webRequest.start();\n", `    ${add}.push(['blocks requests', Date.now(), Date.now()]);\n    webRequest.start();\n`]]);
edit("vapi-background.js", [["                this.normalizeDetails(details);\n                if ( this.suspendDepth", `                if ( details.type === 'main_frame' ) { ${add}.push(['page request seen', details.timeStamp, Date.now()]); }\n                this.normalizeDetails(details);\n                if ( this.suspendDepth`]]);
edit("traffic.js", [["function onHeadersReceived(details) {\n", `function onHeadersReceived(details) {\n    if ( details.type === 'main_frame' ) { ${add}.push(['page answer seen', details.timeStamp, Date.now()]); }\n`]]);
console.log("the copy notes its steps");
