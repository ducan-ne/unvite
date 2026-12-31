# Benchmarks

We compared unvite with Vite 8.3.0 on a MacBook Pro with an M1 Pro and Node.js 26. Both use Rolldown. Vite used the native React and Solid compilers.

## Production builds

Both applications use the React Compiler, Tailwind CSS and source maps. We report the fastest build time and the median peak resident memory (RSS) from eight alternating runs per tool. [All eight T3 Code measurements](results/t3code.csv) are available.

| Application | Modules | unvite | Vite | unvite peak RSS | Vite peak RSS |
|---|---:|---:|---:|---:|---:|
| [Bannerify](https://bannerify.co) dashboard | 10,600 | **0.93 s** | 2.65 s | **573 MiB** | 1,989 MiB |
| [T3 Code](https://github.com/pingdotgg/t3code) web app | 8,400 | **3.34 s** | 9.08 s | **2,161 MiB** | 6,292 MiB |

We used the versions from the Bannerify dashboard lockfile at `9847e4f04` throughout. Vite 8.3.0 uses Rolldown 1.2.8 here. The React benchmarks use `@vitejs/plugin-react` 6.1.1 with `oxc-transform-react` 0.150.0 when the compiler is enabled. Bannerify is private. For T3 Code, both builds use the same application source and omit the custom plugins for translations and license generation.

### Reproduce the T3 Code build

In a fresh checkout of [T3 Code at `b66a3effc64`](https://github.com/pingdotgg/t3code/tree/b66a3effc64), copy [both configs](t3code) into `apps/web`. The upstream workspace aliases Vite to Vite Plus. In the temporary checkout, run `bun pm migrate` from the root. In the generated root `package.json`, set the Vite catalog entry and the `vite` override to `8.3.0`, and add a `rolldown` override of `1.2.8`. In `apps/web/package.json`, pin `@vitejs/plugin-react` to `6.1.1` and add `oxc-transform-react` at `0.150.0`. Run `bun install --ignore-scripts` in `apps/web`.

From that directory, run each build once to warm up, then alternate the following commands eight times. Remove `dist` before each build.

```sh
/usr/bin/time -l unvite build
/usr/bin/time -l node node_modules/vite/bin/vite.js build --config bench.vite.config.ts
```

## Generated apps

Each app has 20 pages, 10 loaded on demand, with one component per file. The tables show medians after one warm-up round. Build results cover five runs per tool and dev server results cover three starts per mode.

| App | Components | unvite | Vite 8.3.0 | Peak RSS, unvite | Peak RSS, Vite | JS gzip, unvite / Vite |
|---|---:|---:|---:|---:|---:|---:|
| React | 1,000 | **0.25 s** | 0.48 s | 198 MiB | 588 MiB | 260 / 266 kB |
| React + Compiler | 1,000 | **0.38 s** | 0.67 s | 300 MiB | 749 MiB | 293 / 299 kB |
| Solid 2 | 1,000 | **0.15 s** | 0.50 s | 161 MiB | 415 MiB | 85 / 86 kB |
| React | 10,000 | **1.13 s** | 1.40 s | 915 MiB | 1,937 MiB | 531 / 548 kB |
| React + Compiler | 10,000 | **2.42 s** | 3.47 s | 2,008 MiB | 3,224 MiB | 766 / 795 kB |
| Solid 2 | 10,000 | **1.22 s** | 2.84 s | 1,177 MiB | 2,482 MiB | 561 / 566 kB |

## Dev server

Startup runs from launching the command until Chromium attaches the first test card to the DOM. We record the timestamp inside the page with a mutation observer. A fresh browser context starts each run. Cold starts clear Vite’s dependency cache. Warm starts reuse it. Bundled mode enables `experimental.bundledDev`.

| App | Components | unvite | Vite cold | Vite warm | Vite bundled |
|---|---:|---:|---:|---:|---:|
| React | 1,000 | **0.85 s** | 1.07 s | 0.87 s | 0.89 s |
| React + Compiler | 1,000 | **0.96 s** | 1.20 s | 1.03 s | 1.00 s |
| Solid 2 | 1,000 | **0.28 s** | 1.23 s | 1.16 s | 0.75 s |
| React | 10,000 | 2.71 s | 5.23 s | 4.52 s | **2.55 s** |
| React + Compiler | 10,000 | 3.69 s | 6.27 s | 5.51 s | **3.55 s** |
| Solid 2 | 10,000 | **2.81 s** | 8.65 s | 8.52 s | 4.42 s |

### Hot updates

We edit the same card three times per start and measure how long the change takes to appear without a page reload. The final column compares resident memory after the edits.

| App | Components | unvite | Vite warm | Vite bundled | RSS in MiB, unvite / warm / bundled |
|---|---:|---:|---:|---:|---:|
| React | 1,000 | 70 ms | 171 ms | 76 ms | 496 / 403 / 788 |
| React + Compiler | 1,000 | 74 ms | 168 ms | 83 ms | 578 / 411 / 926 |
| Solid 2 | 1,000 | 49 ms | 134 ms | 62 ms | 198 / 336 / 386 |
| React | 10,000 | 113 ms | 468 ms | 151 ms | 1,485 / 803 / 2,106 |
| React + Compiler | 10,000 | 123 ms | 445 ms | 171 ms | 2,246 / 953 / 2,878 |
| Solid 2 | 10,000 | 115 ms | 245 ms | 154 ms | 1,123 / 936 / 1,812 |

Vite’s bundled mode opened both 10,000-component React apps faster. unvite applied edits faster in all six cases. Vite with a warm dependency cache used less memory after edits in all six cases.

[Detailed results for 1,000 components](results/1000.json) · [Detailed results for 10,000 components](results/10000.json)

## Reproduce the generated benchmarks

From this directory on macOS, with Bun, Node.js and unvite on your path, run the following commands.

```sh
bun install
bunx playwright-core install chromium-headless-shell
bun run.ts --components 1000 --runs 5 --starts 3
bun run.ts --components 10000 --runs 5 --starts 3
```

[app.ts](app.ts) generates equivalent configs and includes Tailwind CSS in every app. React apps also import Recharts, Motion, TanStack Query and Lucide. [run.ts](run.ts) alternates the tools and saves detailed results in `.work/`. Set `UNVITE` to an absolute binary path or pass a single app name such as `react-compiler` to measure just that case.
