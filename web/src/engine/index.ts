// The rule engine in the browser: `crates/sietch-wasm`, built by
// `scripts/engine.mjs`. It checks staged config text, runs the rule tests
// and makes rule edits with comments kept, without asking the daemon.

import wasmUrl from "./sietch.wasm?url";
import type { EngineAnswer, EngineCall } from "../api.generated";

type Exports = {
  memory: WebAssembly.Memory;
  sietch_input: (len: number) => number;
  sietch_call: () => number;
  sietch_output: () => number;
};

export type Engine = (call: EngineCall) => EngineAnswer;

let loading: Promise<Engine> | null = null;

async function instantiate(): Promise<Engine> {
  const response = await fetch(wasmUrl);
  if (!response.ok) throw new Error(`can't load the rule engine: ${response.status}`);
  const { instance } = await WebAssembly.instantiate(await response.arrayBuffer(), {});
  const x = instance.exports as unknown as Exports;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  return (call) => {
    const input = encoder.encode(JSON.stringify(call));
    const at = x.sietch_input(input.length);
    new Uint8Array(x.memory.buffer, at, input.length).set(input);
    const len = x.sietch_call();
    // Read after the call: memory may have grown, which replaces the buffer.
    const output = new Uint8Array(x.memory.buffer, x.sietch_output(), len);
    return JSON.parse(decoder.decode(output)) as EngineAnswer;
  };
}

/** The engine, loaded once; a failed load is tried again next time. */
export function loadEngine(): Promise<Engine> {
  loading ??= instantiate().catch((err: unknown) => {
    loading = null;
    throw err;
  });
  return loading;
}
