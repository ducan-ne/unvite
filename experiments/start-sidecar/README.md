# TanStack Start's compiler: a Bun sidecar against oj's Rust port

`src/main.ts` runs `StartCompiler` of `@tanstack/start-plugin-core` behind stdin and stdout, one JSON message a line. `host/` drives it as a bundler would, or runs the port in `oj_compiler` in its own process.

```sh
bun install
bun build src/main.ts --target=bun --compile --aot --outfile=<work>/bins/aot
bun corpus.ts ~/projects/bannerify <work>/corpus
CARGO_TARGET_DIR=<work>/host-target cargo build --release --manifest-path host/Cargo.toml
python3 bench.py <work>
bun compare.ts <output of one backend> <output of the other>
```

2026-12-26, M1 Pro, loaded machine, median, each file compiled for the client, the server and the provider. The Rust columns are the server functions alone; with the middleware, environment and `ClientOnly` passes, 20 files take about 30 ms:

| Files | Bun, not compiled | AOT sidecar | Rust, 1 thread | Rust, 8 threads |
|---|---|---|---|---|
| 1 | 122 ms, 71 MB | 26 ms, 36 MB | 1 ms, 6 MB | 1 ms, 6 MB |
| 20 | 367 ms, 224 MB | 304 ms, 127 MB | 20 ms, 9 MB | 9 ms, 10 MB |
| 100 | 1,158 ms, 637 MB | 1,502 ms, 457 MB | 95 ms, 11 MB | 25 ms, 14 MB |
| 437 | 3,939 ms, 1,890 MB | 5,962 ms, 1,510 MB | 382 ms, 18 MB | 93 ms, 23 MB |

The two give the same statements for the 437 files (two forms of `createServerFn`) and for the 31 fixtures of TanStack's own tests (server functions, middleware, isomorphic and environment functions, `ClientOnly`). `--compile` without `--aot` does not find `@babel/traverse`. The AOT executable is 72 MB.
