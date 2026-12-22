import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const js = process.argv[2], path = join(js, "start.js");
let text = readFileSync(path, "utf8");
const change = (from, to) => { if (text.split(from).length !== 2) throw new Error(`not exactly one ${from}`); text = text.replace(from, () => to); };
change("const ardiaSeedFromPackage = async ( ) => {\n", `const ardiaUnchanged = async selected => {
    const strings = {
        dynamicFilteringString: µb.dynamicFilteringDefault,
        urlFilteringString: [],
        hostnameSwitchesString: µb.hostnameSwitchesDefault,
        netWhitelist: µb.defaultTrustedSiteDirectives,
    };
    const own = Object.keys(µb.userSettingsDefault);
    const bin = await vAPI.storage.get([ ...own, ...Object.keys(strings), 'hiddenSettings', 'user-filters', 'selectedFilterLists', 'ardiaReloadPending' ]);
    if ( bin instanceof Object === false ) { return false; }
    const same = (a, b) => a.slice().sort().join('\\n') === b.slice().sort().join('\\n');
    const lines = value => (Array.isArray(value) ? value : String(value).split('\\n')).map(line => line.trim()).filter(line => line !== '');
    if ( own.some(key => bin[key] !== undefined) ) { return false; }
    if ( bin.ardiaReloadPending !== undefined ) { return false; }
    if ( bin.hiddenSettings !== undefined && (bin.hiddenSettings instanceof Object === false || Object.keys(bin.hiddenSettings).length !== 0) ) { return false; }
    if ( bin['user-filters'] !== undefined && (typeof bin['user-filters'] !== 'string' || bin['user-filters'].trim() !== '') ) { return false; }
    for ( const [ key, standard ] of Object.entries(strings) ) {
        if ( bin[key] !== undefined && same(lines(bin[key]), standard) === false ) { return false; }
    }
    return Array.isArray(bin.selectedFilterLists) && same(bin.selectedFilterLists, selected);
};

const ardiaRebuild = async ( ) => {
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
    await vAPI.storage.remove('ardiaPackagedEngine');
    times.saved = Date.now();
};

const ardiaSeedFromPackage = async ( ) => {
`);
change("        if ( stored instanceof Object && stored.version !== undefined ) { return; }\n", `        const update = stored instanceof Object && stored.version !== undefined;
        if ( update && stored.version === vAPI.app.version ) {
            const { ardiaPackagedEngine } = await vAPI.storage.get('ardiaPackagedEngine');
            if ( ardiaPackagedEngine !== undefined ) { µb.ardiaPackaged = true; µb.compiledFormatChanged = true; }
            return;
        }
`);
change("        await cacheStorage.seedFilteringEngines(seed.storage);\n", `        if ( update ) {
            if ( await ardiaUnchanged(selected) !== true ) { return; }
            const engine = { ardiaPackagedEngine: vAPI.app.version };
            for ( const name of [ 'Main', 'ExtFilteringEngine', 'NetFilteringEngine' ] ) {
                const key = 'cache/selfie/staticArdia2' + name;
                if ( typeof seed.storage[key] !== 'string' ) { return; }
                engine[key] = seed.storage[key];
            }
            await cacheStorage.seedFilteringEngines(engine);
            µb.ardiaPackaged = true;
            return;
        }
        await cacheStorage.seedFilteringEngines(seed.storage);
`);
change("    µb.compiledFormatChanged = true;\n    µb.selfieManager.destroy();\n", "    µb.compiledFormatChanged = true;\n    if ( µb.ardiaPackaged !== true ) { µb.selfieManager.destroy(); }\n");
change("    ubolog(`All ready ${µb.supportStats.allReadyAfter} after launch`);\n", "    ubolog(`All ready ${µb.supportStats.allReadyAfter} after launch`);\n    if ( µb.ardiaPackaged === true ) {\n        if ( selfieIsValid === true ) { setTimeout(ardiaRebuild, 8000); } else { vAPI.storage.remove('ardiaPackagedEngine'); }\n    }\n");
writeFileSync(path, text);
console.log("the copy starts with the packaged engine after an update");
