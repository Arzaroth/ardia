import { copyFileSync, existsSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gzipSync } from "node:zlib";
const [serializer, out, ...seeds] = process.argv.slice(2);
const mjs = join(mkdtempSync(join(tmpdir(), "s14e-")), "s14e.mjs"); copyFileSync(serializer, mjs);
const lib = await import(mjs);
const index = [];
for (const file of seeds) {
  const { env, storage } = JSON.parse(readFileSync(file, "utf8"));
  const selected = storage.selectedFilterLists, name = `engine-${index.length}.gz`;
  const read = (part) => lib.deserialize(storage["cache/selfie/staticArdia2" + part]);
  const net = read("NetFilteringEngine"), blocks = [], put = (array) => { blocks.push(Buffer.from(array.buffer, array.byteOffset, array.byteLength)); return array.length; };
  const lengths = [put(net.destHNTrieContainer.buf32), put(net.origHNTrieContainer.buf32), put(net.bidiTrie.buf32), put(net.filterData)];
  for (const part of ["destHNTrieContainer", "origHNTrieContainer", "bidiTrie"]) net[part].buf32 = null;
  net.filterData = null;
  let head = Buffer.from(JSON.stringify({ lengths, text: lib.serialize({ main: read("Main"), ext: read("ExtFilteringEngine"), net }) }));
  head = Buffer.concat([head, Buffer.alloc((4 - head.length % 4) % 4, 32)]);
  const size = Buffer.alloc(4); size.writeUInt32LE(head.length);
  const plain = Buffer.concat([size, head, ...blocks]);
  writeFileSync(join(out, name), gzipSync(plain, { level: 9 }));
  index.push({ version: storage.version, env, selected, file: name });
  console.log(name, selected.length - 1, "lists,", (plain.length / 1e6).toFixed(2), "MB plain,", (statSync(join(out, name)).size / 1e6).toFixed(2), "MB gzip");
}
writeFileSync(join(out, "engines.json"), JSON.stringify(index));
