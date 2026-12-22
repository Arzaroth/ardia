const STOP = /^(partition_alloc|base)::(internal::)?(OnNoMemory(Internal)?|TerminateBecauseOutOfMemory)$/;
const PASSES_IT_ON = [
  /^(partition_alloc|allocator_shim|std)::/,
  /^(__alloc_token_|operator (new|delete)\b|_*(malloc|calloc|realloc|posix_memalign)(_|$))/,
  /^base::(internal::OnNoMemory|TerminateBecauseOutOfMemory)/,
  /^blink::(ReportV8OOMError|PartitionsOutOfMemoryUsing\w+|Partitions::HandleOutOfMemory|Vector::\w+)$/,
  /^v8::Utils::ReportOOMFailure$/,
  /^v8::internal::(V8|Heap)::FatalProcessOutOfMemory$/,
  /^v8::internal::Heap::(CheckIneffectiveMarkCompact|Collect\w*Garbage)$/,
  /^v8::internal::(HeapAllocator|Factory::CodeBuilder)::/,
];
const STOP_DEPTH = 3;

export type MemoryStop = { at: number; cause: string };

export function rustPath(symbol: string): string {
  const names: string[] = [];
  let rest = symbol.replace(/^_*R/, "");
  while (rest) {
    const skipped = /^[sB][0-9A-Za-z]*_/.exec(rest);
    const sized = /^(\d+)_?/.exec(rest);
    if (skipped) rest = rest.slice(skipped[0].length);
    else if (sized && /^[A-Za-z_]\w*$/.test(rest.slice(sized[0].length, sized[0].length + Number(sized[1])))) {
      names.push(rest.slice(sized[0].length, sized[0].length + Number(sized[1])));
      rest = rest.slice(sized[0].length + Number(sized[1]));
    } else rest = rest.slice(1);
  }
  return names.join("::");
}

export function shortName(symbol: string): string {
  if (/^_*R[A-Z]/.test(symbol)) return rustPath(symbol) || symbol;
  let text = symbol.replace(/^invocation function for block in /, "").replace(/ \(identical code folded\)$/, "").replaceAll("(anonymous namespace)::", "").replace(/^decltype\((?:[^()]|\([^()]*\))*\)\s*/, "");
  if (/^_*(\d+)?[-+]\[/.test(text)) return text;
  for (let before = ""; before !== text; ) {
    before = text;
    text = text.replace(/<[^<>]*>/g, "");
  }
  return text.replace(/\(.*$/, "").replace(/\[abi:\w+\]/g, "").replace(/^(?:[\w:]+[&*]*\s+)+(?=[\w:~]+$)/, "").trim() || symbol;
}

export function memoryStop(innermostFirst: (string | null)[]): MemoryStop | null {
  const names = innermostFirst.map((symbol) => (symbol ? shortName(symbol) : ""));
  const stop = names.slice(0, STOP_DEPTH).findIndex((name) => STOP.test(name));
  if (stop < 0) return null;
  const below = names.findIndex((name, i) => i > stop && !PASSES_IT_ON.some((passes) => passes.test(name)));
  const at = below < 0 ? names.length : below;
  return { at, cause: names[at] ?? "" };
}
