/* PDF → 앱용 HTML 변환 일꾼 (Rust로 만든 WASM, parser/paper_parser.wasm).
   · 화면이 멈추지 않게 따로 도는 Worker에서 변환한다.
   · 이 일꾼은 인터넷이 필요 없다: 시작하자마자 통신 API를 모두 지운다.
     (WASM 파일은 앱 화면이 받아서 넘겨 줌 → 여기서는 아무것도 내려받지 않음) */

for (const k of ["fetch", "XMLHttpRequest", "WebSocket", "EventSource", "WebTransport", "importScripts", "BroadcastChannel"]) {
  try { Object.defineProperty(self, k, { value: undefined, writable: false, configurable: false }); } catch { /* 이미 없음 */ }
}

/** 변환기(parser/src/lib.rs)가 내보내는 함수들 */
interface ParserExports {
  memory: WebAssembly.Memory;
  alloc(n: number): number;
  convert_pdf(pdf: number, pdfLen: number, name: number, nameLen: number): number;
  out_ptr(): number;
  out_len(): number;
}

function parserExports(x: WebAssembly.Exports): ParserExports {
  const fns = ["alloc", "convert_pdf", "out_ptr", "out_len"];
  if (!(x["memory"] instanceof WebAssembly.Memory) || fns.some(f => typeof x[f] !== "function")) {
    throw new Error("변환기 파일이 맞지 않아요");
  }
  return x as unknown as ParserExports;   // 위에서 모양을 확인함
}

let mod: WebAssembly.Module | null = null;

self.onmessage = async (ev: MessageEvent<ParseRequest>) => {
  const { id, wasm, pdf, name } = ev.data;
  const reply = (r: ParseReply) => { self.postMessage(r); };
  try {
    if (!mod) {
      if (!wasm) throw new Error("변환기가 아직 준비되지 않았어요");
      mod = await WebAssembly.compile(wasm);
    }
    // 변환기는 바깥 기능을 쓰지 않음. 혹시 불리면 바로 멈추도록 빈 함수를 줌
    const imports: Record<string, Record<string, () => never>> = {};
    for (const i of WebAssembly.Module.imports(mod)) {
      (imports[i.module] ??= {})[i.name] = () => { throw new Error("지원하지 않는 기능: " + i.name); };
    }
    // 논문마다 새로 만들어서 다 쓴 메모리는 버려지게 함
    const inst = await WebAssembly.instantiate(mod, imports);
    const e = parserExports(inst.exports);
    const put = (bytes: Uint8Array) => {
      const p = e.alloc(bytes.length);
      new Uint8Array(e.memory.buffer, p, bytes.length).set(bytes);
      return p;
    };
    const pdfBytes = new Uint8Array(pdf);
    const nameBytes = new TextEncoder().encode(name || "paper");
    const code = e.convert_pdf(put(pdfBytes), pdfBytes.length, put(nameBytes), nameBytes.length);
    const text = new TextDecoder().decode(new Uint8Array(e.memory.buffer, e.out_ptr(), e.out_len()));
    reply({ id, ok: code === 0, text });
  } catch (err) {
    reply({ id, ok: false, text: "변환하지 못했어요 (" + (err instanceof Error ? err.message : String(err)) + ")" });
  }
};
