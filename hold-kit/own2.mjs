import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const wait = process.argv[3] ?? "30000";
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
change("    ubolog(`All ready ${µb.supportStats.allReadyAfter} after launch`);\n", "    ubolog(`All ready ${µb.supportStats.allReadyAfter} after launch`);\n    if ( µb.ardiaPackaged === true ) { if ( selfieIsValid === true ) { setTimeout(ardiaRebuild, " + wait + "); } else { vAPI.storage.remove('ardiaRebuildPending'); } }\n");
change("µb.isReadyPromise = (async function start() {\n", `const ardiaEngineFits = async ( ) => {
    const says = why => { µb.ardiaRefused = why; return false; };
    const { assetCacheRegistry: registry } = await cacheStorage.get('assetCacheRegistry') ?? {};
    const main = await io.fromCache('selfie/staticArdia2Main');
    if ( registry instanceof Object === false || main instanceof Object === false ) { return says('no saved engine'); }
    if ( main.magic !== µb.systemSettings.selfieMagic || main.availableFilterLists instanceof Object === false ) { return says('other format'); }
    const parts = [ 'Main', 'ExtFilteringEngine', 'NetFilteringEngine' ].map(name => registry['selfie/staticArdia2' + name]?.writeTime);
    if ( parts.some(time => typeof time !== 'number') ) { return says('no save time'); }
    const saved = Math.min(...parts);
    const on = Object.entries(main.availableFilterLists).filter(([ , list ]) => list.off !== true).map(([ key ]) => key);
    if ( on.sort().join('\\n') !== µb.selectedFilterLists.slice().sort().join('\\n') ) { return says('other lists'); }
    const lists = µb.selectedFilterLists.filter(key => key !== µb.userFiltersPath);
    for ( const key of lists ) {
        const time = registry['compiled/' + key]?.writeTime;
        if ( time !== undefined && time > saved ) { return says('newer list ' + key); }
        if ( registry[key]?.writeTime > saved ) { return says('newer download ' + key); }
    }
    const text = (await µb.loadUserFilters())?.content;
    if ( typeof text !== 'string' ) { return says('own filters unreadable'); }
    const count = main.availableFilterLists[µb.userFiltersPath]?.entryCount ?? 0;
    if ( text.trim() === '' ) { return count === 0 || says('own filters deleted'); }
    const compiled = await io.fromCache('compiled/' + µb.userFiltersPath);
    const time = registry['compiled/' + µb.userFiltersPath]?.writeTime;
    if ( typeof compiled !== 'string' || typeof time !== 'number' || time > saved ) { return says('own filters not in the engine'); }
    if ( compiled !== µb.compileFilters(text, { assetKey: µb.userFiltersPath, trustedSource: µb.isTrustedList(µb.userFiltersPath) }) ) { return says('own filters changed'); }
    return true;
};

µb.isReadyPromise = (async function start() {
`);
change("        selfieIsValid = await µb.selfieManager.load();\n", "        if ( µb.ardiaPackaged === true && await ardiaEngineFits().catch(reason => { µb.ardiaRefused = String(reason); return false; }) !== true ) {\n            µb.ardiaPackaged = false;\n            µb.selfieManager.destroy();\n            vAPI.storage.remove('ardiaRebuildPending');\n        }\n        selfieIsValid = await µb.selfieManager.load();\n");
writeFileSync(path, text);
const constant = join(js, "resources/set-constant.js");
const was = readFileSync(constant, "utf8"), mark = "    const logPrefix = safe.makeLogPrefix('set-constant', chain, rawValue);\n";
if (was.split(mark).length !== 2) throw new Error("set-constant changed");
writeFileSync(constant, was.replace(mark, () => mark + "    self.hkNew = 1;\n"));
console.log("the copy starts with the person's own engine");
