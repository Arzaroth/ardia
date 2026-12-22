import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const js = process.argv[2], path = join(js, "start.js");
let text = readFileSync(path, "utf8");
const change = (from, to) => { if (text.split(from).length !== 2) throw new Error(`not exactly one ${from}`); text = text.replace(from, () => to); };
change("µb.isReadyPromise = (async function start() {\n", `const ardiaRebuild = async ( ) => {
    const times = µb.ardiaTimes = { begins: Date.now() };
    for ( const key of µb.selectedFilterLists.slice() ) {
        const from = Date.now();
        await µb.getCompiledFilterList(key);
        times[key] = Date.now() - from;
        await new Promise(resolve => { setTimeout(resolve, 50); });
    }
    µb.compiledFormatChanged = false;
    times.compiled = Date.now();
    await µb.loadFilterLists();
    times.swapped = Date.now();
    await µb.selfieManager.create();
    await new Promise(resolve => { setTimeout(resolve, 4000); });
    await vAPI.storage.remove('ardiaRebuildPending');
    times.saved = Date.now();
};

µb.isReadyPromise = (async function start() {
`);
change("    if ( thisVersionInt === lastVersionInt ) { return; }\n", `    if ( thisVersionInt === lastVersionInt ) {
        const { ardiaRebuildPending } = await vAPI.storage.get('ardiaRebuildPending');
        if ( ardiaRebuildPending !== undefined ) { µb.ardiaPackaged = true; µb.compiledFormatChanged = true; }
        return;
    }
`);
change("        version: vAPI.app.version,\n        versionUpdateTime: Date.now(),\n", "        version: vAPI.app.version,\n        versionUpdateTime: Date.now(),\n        ardiaRebuildPending: vAPI.app.version,\n");
change("    µb.compiledFormatChanged = true;\n    µb.selfieManager.destroy();\n", "    µb.compiledFormatChanged = true;\n    µb.ardiaPackaged = true;\n");
change("    ubolog(`All ready ${µb.supportStats.allReadyAfter} after launch`);\n", "    ubolog(`All ready ${µb.supportStats.allReadyAfter} after launch`);\n    if ( µb.ardiaPackaged === true ) { if ( selfieIsValid === true ) { setTimeout(ardiaRebuild, 30000); } else { vAPI.storage.remove('ardiaRebuildPending'); } }\n");
writeFileSync(path, text);
console.log("the copy starts with the person's own engine");
