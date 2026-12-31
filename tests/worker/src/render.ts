import engine from "./add.wasm"
import engineUrl from "./add.wasm?url"
import { side } from "./shapes"

declare const ROLE: string

export class Renderer {}

export default {
  fetch: async () => {
    const { exports } = await WebAssembly.instantiate(engine, {})
    return new Response(`${ROLE} ${engineUrl} ${(exports.add as (a: number, b: number) => number)(side, 40)}`)
  },
}
