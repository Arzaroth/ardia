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
    await new Promise(resolve => { setTimeout(resolve, 4000); });
    await vAPI.storage.remove('ardiaPackagedEngine');
    times.saved = Date.now();
};

const ardiaSeedFromPackage = async ( ) => {
`);
change("        if ( stored instanceof Object && stored.version !== undefined ) { return; }\n", `        if ( stored instanceof Object && stored.version !== undefined ) {
            if ( stored.version === vAPI.app.version ) {
                const { ardiaPackagedEngine } = await vAPI.storage.get('ardiaPackagedEngine');
                if ( ardiaPackagedEngine === undefined ) { return; }
                µb.compiledFormatChanged = true;
            }
            const env = vAPI.webextFlavor.env.slice().sort().join(' ');
            for ( const one of await fetch('/ardia-seed/engines.json').then(r => r.json()) ) {
                if ( one.version !== vAPI.app.version || one.env.slice().sort().join(' ') !== env ) { continue; }
                if ( await ardiaUnchanged(one.selected) !== true ) { continue; }
                µb.ardiaEngine = ardiaUnpack(one.file).catch(( ) => undefined);
                await vAPI.storage.set({ ardiaPackagedEngine: vAPI.app.version });
                break;
            }
            return;
        }
`);
change("const ardiaRebuild = async ( ) => {\n", `const ardiaUnpack = async file => {
    const from = Date.now();
    const packed = await fetch('/ardia-seed/' + file);
    const bytes = await new Response(packed.body.pipeThrough(new DecompressionStream('gzip'))).arrayBuffer();
    const headSize = new DataView(bytes).getUint32(0, true);
    const { lengths, text } = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes, 4, headSize)));
    const engine = ardiaDeserialize(text);
    let at = 4 + headSize;
    const take = (Type, i) => { const array = new Type(bytes.slice(at, at + lengths[i] * 4)); at += lengths[i] * 4; return array; };
    engine.net.destHNTrieContainer.buf32 = take(Uint32Array, 0);
    engine.net.origHNTrieContainer.buf32 = take(Uint32Array, 1);
    engine.net.bidiTrie.buf32 = take(Uint32Array, 2);
    engine.net.filterData = take(Int32Array, 3);
    if ( at !== bytes.byteLength ) { throw new Error('packaged engine: wrong size'); }
    µb.ardiaUnpackedIn = Date.now() - from;
    return engine;
};

const ardiaLoadPackaged = async ( ) => {
    const engine = await µb.ardiaEngine;
    if ( engine === undefined || engine.main.magic !== µb.systemSettings.selfieMagic ) { return false; }
    if ( await µb.loadRedirectResources() !== true ) { return false; }
    µb.availableFilterLists = engine.main.availableFilterLists;
    if ( await staticExtFilteringEngine.fromSelfie(engine.ext) !== true ) { return false; }
    return staticNetFilteringEngine.fromSelfie(engine.net) === true;
};

const ardiaRebuild = async ( ) => {
`);
change("        selfieIsValid = await µb.selfieManager.load();\n", "        selfieIsValid = µb.ardiaEngine !== undefined\n            ? µb.ardiaPackaged = await ardiaLoadPackaged()\n            : await µb.selfieManager.load();\n");
change("    ubolog(`All ready ${µb.supportStats.allReadyAfter} after launch`);\n", "    ubolog(`All ready ${µb.supportStats.allReadyAfter} after launch`);\n    if ( µb.ardiaPackaged === true ) { setTimeout(ardiaRebuild, 30000); }\n");
change("import webRequest from './traffic.js';\n", "import webRequest from './traffic.js';\nimport { deserialize as ardiaDeserialize } from './s14e-serializer.js';\n");
writeFileSync(path, text);
console.log("the copy starts with the packaged engine for its own list selection");
