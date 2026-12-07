// 引擎的 wasm 后端：几个 C 接口，参数和结果都是 JSON（见 wasm/src/lib.rs）。没有 wasm-bindgen，所以胶水就这么点。
import type { Action, State } from './types';

interface Exports {
  memory: WebAssembly.Memory;
  sa_alloc(len: number): number;
  sa_free(ptr: number, len: number): void;
  sa_result_ptr(): number;
  sa_load(ptr: number, len: number): number;
  sa_new_game(ptr: number, len: number): number;
  sa_act(ptr: number, len: number): number;
  sa_auto(): number;
  sa_state(): number;
}

type Reply = { ok: true; state: State } | { ok: false; error: string };

const enc = new TextEncoder();
const dec = new TextDecoder();
let ex: Exports;

export async function initEngine(base: string): Promise<void> {
  const res = await fetch(`${base}sa_engine_wasm.wasm`);
  const { instance } = await WebAssembly.instantiate(await res.arrayBuffer(), {});
  ex = instance.exports as unknown as Exports;
}

function read(n: number): Reply {
  return JSON.parse(dec.decode(new Uint8Array(ex.memory.buffer, ex.sa_result_ptr(), n)));
}

function withText(fn: (ptr: number, len: number) => number, text: string): Reply {
  const bytes = enc.encode(text);
  const ptr = ex.sa_alloc(bytes.length);
  new Uint8Array(ex.memory.buffer, ptr, bytes.length).set(bytes);
  const n = fn(ptr, bytes.length);
  ex.sa_free(ptr, bytes.length);
  return read(n);
}

export const engine = {
  load: (pack: string) => withText((p, l) => ex.sa_load(p, l), pack),
  newGame: (decks: string[][], seed: number) => withText((p, l) => ex.sa_new_game(p, l), JSON.stringify({ decks, seed })),
  act: (action: Action) => withText((p, l) => ex.sa_act(p, l), JSON.stringify(action)),
  auto: () => read(ex.sa_auto()),
  state: () => read(ex.sa_state()),
};
