// What `import init from "./file.wasm?init"` calls, as in Vite.
export default async (url, imports) => {
  const response = await fetch(url)
  // A server that does not know the type would make `compileStreaming` fail.
  const isWasm = (response.headers.get("Content-Type") || "").startsWith("application/wasm")
  const module = isWasm
    ? await WebAssembly.compileStreaming(response)
    : await WebAssembly.compile(await response.arrayBuffer())
  return WebAssembly.instantiate(module, imports || {})
}
