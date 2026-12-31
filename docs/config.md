# unvite.toml

It is `vite.config.ts` as TOML: the options have the names, the places and the defaults of [Vite](https://vite.dev/config/). All of it is optional. An editor completes it with the schema, which `unvite --schema` prints:

```toml
#:schema https://raw.githubusercontent.com/ducan-ne/unvite/main/unvite.schema.json
base = "/app/"
plugins = ["tanstack-router", "tailwindcss", "react-compiler", "./plugins/yaml.lua"]

[build]
outDir = "../dist"
emptyOutDir = true
target = "chrome130"

[build.rolldownOptions.output.codeSplitting]
groups = [{ name = "react", test = 'node_modules/(react|react-dom|scheduler)/' }]

[resolve.alias]
"@" = "./src"
"moment/*" = "./src/stubs/moment.ts"

[define]
__API__ = '"${API_ORIGIN:-https://api.example.com}"'
__DEBUG__ = false
```

| Section | Options |
|---|---|
| Top | `base`, `input`, `define`, `plugins`, `publicDir`, `envDir`, `envPrefix`, `appType` (`spa` or `mpa`), `assetsInclude`, `tsconfig` |
| `build` | `outDir`, `emptyOutDir`, `assetsDir`, `assetsInlineLimit`, `target`, `cssTarget`, `cssMinify`, `cssCodeSplit`, `minify`, `sourcemap`, `manifest`, `modulePreload`, `copyPublicDir`, `reportCompressedSize`, `chunkSizeWarningLimit`, `rolldownOptions` |
| `resolve` | `alias`, `dedupe`, `conditions`, `mainFields`, `extensions`, `preserveSymlinks` |
| `css` | `modules`, `preprocessorOptions.scss` and `.sass`: `additionalData`, `loadPaths` |
| `worker` | `format`, `rolldownOptions` |
| `server`, `preview` | See [below](#the-dev-server) |
| `environments` | See [below](#environments) |
| `html` | Not in Vite. `head`: a file with HTML for the end of `<head>`. `serviceWorker`: a file that becomes `/sw.js`. With TanStack Start only the second, and it needs a `shell` |
| `prerender` | Not in Vite. Pages of an app with TanStack Start as files, and `sitemap.xml`: see [plugins.md](plugins.md#prerendering) |

What differs from Vite, because a TOML file has no code:

- **`build.rolldownOptions`** has the [options of Rolldown](https://rolldown.rs/reference/) that are values. The schema has them all. `rollupOptions`, its old name, is an error.
- **`build.rolldownOptions.experimental`** has the [experimental options](https://rolldown.rs/reference/InputOptions.experimental) of Rolldown, except `incrementalBuild`: a build runs one time. `chunkImportMap = true` puts the import map in each page, so a chunk that changes does not change the names of those that import it. It is for an app with an `index.html`, and takes the URL from `base`. A Worker keeps `import source` as it is, whatever `wasmSourcePhase` says. The dev server ignores `chunkImportMap` and `onDemandWrapping`.
- **`define`** takes a string as a JavaScript expression, so a text needs quotes of its own: `'"text"'`. Each other value stands for itself.
- **`resolve.alias`** takes a path from the root if it starts with `./`, `../` or `/`, and the name of a package otherwise. A key that ends with `/*` gives one file to all the imports under it, for a stub.
- **`${NAME}`** in a string is a variable of the environment, and `${NAME:-default}` has a default for one that is not set or empty. `$${` stands for `${`. Files such as `.env` give values to `import.meta.env.VITE_*` only.
- An option that unvite does not have stops it, with what to write instead: `optimizeDeps`, `css.postcss`, `build.lib`, `ssr` and the others that need JavaScript or have nothing to do here.

An import and `import.meta.glob` know the `paths` of `tsconfig.json`. Each file has those of the nearest one that lists it in `include`, as in TypeScript, so each package of a monorepo keeps its own. `tsconfig = "tsconfig.json"` takes one for all files. An import that leads nowhere stops the build: put a module that the page brings by itself in `build.rolldownOptions.external`.

A deploy removes the files of the one before it, so a page that is open can miss a lazy chunk. It then gets the event `vite:preloadError` on `window`, with the error in `payload`. `event.preventDefault()` keeps the error from the app, for a listener that reloads the page.

## What an import can ask for

| Import | Gives |
|---|---|
| An image, a font or another file | Its URL, or a data URL if it is smaller than `assetsInlineLimit` |
| `?url`, `?no-inline`, `?inline` | The URL, never or always as data. `?inline` of a stylesheet gives its text |
| `?raw` | The text of the file |
| `*.module.css`, `*.scss`, `*.sass` | CSS modules and Sass, also together |
| `?worker`, `?sharedworker` | A class that starts the worker, with `&inline` in the code and with `&url` as a URL. `new Worker(new URL("./worker.ts", import.meta.url))` works too |
| `file.wasm?init` | A function that starts the module of WebAssembly |
| `logo.svg?react` | A component, with the plugin `svgr` |
| `import.meta.glob("./*.ts")`, `` import(`./pages/${name}.ts`) `` | All the files that match |

In an HTML file, `%VITE_NAME%` is `import.meta.env.VITE_NAME`, and the pictures, icons and stylesheets that it names go into the build.

## The dev server

`unvite` works as Vite does with `experimental.bundledDev`: Rolldown bundles the app in memory, and the page gets the modules that a change touches. The page has Vite's own client, so `import.meta.hot`, the error overlay and the messages in the console are those of Vite. React Refresh is always on, and so is that of Solid in an app with the plugin `solid`. A lazy import is bundled when the page asks for it.

A change of `unvite.toml`, a `.env` file, `tsr.config.json` or a Lua plugin starts the server again, on the same port. A change of an HTML file loads the page again.

```toml
[server]
port = 3000
open = true
hmr = { overlay = false }

[server.proxy]
"/api" = "http://localhost:8787"
"/ws" = { target = "ws://localhost:8787", ws = true }
"^/v[0-9]+/" = { target = "https://api.example.com", changeOrigin = true, rewrite = ["^/v[0-9]+", ""] }
```

| Key of `server` | As in Vite |
|---|---|
| `host` | An address, or `true` for all of them. `localhost` by default |
| `port`, `strictPort` | 5173, and the next free port unless `strictPort` is true |
| `open` | `true`, or the path of a page |
| `proxy` | A URL, or `target`, `changeOrigin`, `ws` and `rewrite`: a regular expression and its replacement. The longest key that matches wins |
| `cors` | `true` for all origins, `false` for none. By default pages of localhost can read what the server sends |
| `allowedHosts` | Names of the server besides localhost, or `true` for any |
| `headers` | Headers of each response |
| `hmr` | `false` for no updates, or `overlay`, `protocol`, `host` and `clientPort` for a server behind a proxy |
| `https` | `cert` and `key`: the files of a certificate. The plugin `basic-ssl` makes one |

`[preview]` has the same keys but `hmr`. It takes from `[server]` what it does not have, except `port` (4173) and `open`.

The dev server has no app that renders on a server, because that has to run JavaScript, and it does not build the scripts and Workers of other environments. It ignores `minify`, and `external` and `output` of `rolldownOptions`. An app whose `input` is a script for another page gets its own `index.html`, if it has one.

## Environments

`[environments.<name>]` has what differs in one build: `input`, `consumer`, `define`, `resolve` and `build`. A table adds to the one at the top of the file, all else replaces it. What is for the whole app, such as `resolve.alias` and `build.outDir`, goes at the top only.

| Name | Builds |
|---|---|
| `client` | The pages. With TanStack Start, `input` has [scripts for them](plugins.md#scripts-of-a-page) |
| `ssr` | The Worker of an app with TanStack Start, or with Solid and `ssr` |
| Another one | One script that no page loads, as `<name>.js` next to the pages |
| Another one with `consumer = "server"` | A Cloudflare Worker without pages, as `<name>/index.js` in `outDir` |

```toml
input = ["onboarding.html", "settings.html"]

[environments.background]
input = "src/background.ts"

[environments.content]
input = "src/content.ts"
build.rolldownOptions.output.format = "iife"
```

A script is one file without chunks, unless `output.codeSplitting` is true. It can import a stylesheet with `?url` or `?inline`, or with the plugin `css-injected-by-js`.

A script in the `input` of `client` is for the page of another program, such as a server with templates. It has chunks and stylesheets, and `build.manifest` tells the server which.

## Workers

```toml
[environments.api]
consumer = "server"
input = "src/api.ts"
```

This writes `dist/api/index.js`, its chunks and the `.wasm` files that it imports, which the runtime compiles. An app of Workers needs no `index.html`, and one `unvite.toml` can have several. An app with pages in `outDir` cannot have one, because its code would be public: give the Worker a folder and an `unvite.toml` of its own.

The `wrangler.jsonc` points to the output, with `no_bundle`: see [plugins.md](plugins.md#tanstack-start). `wrangler dev` loads the Worker again after each build.

## Command line

| Option | Of | |
|---|---|---|
| `--mode <name>` | dev, build | Reads `.env.<name>`. `development` for the dev server, `production` for the build |
| `--define NAME=EXPRESSION` | dev, build | A constant of the code |
| `--base <path>` | all | Wins over `base` |
| `--sourcemap`, `--outDir <folder>`, `--emptyOutDir` | build | Win over `[build]`. `preview` has `--outDir` too |
| `--host [address]`, `--port <port>`, `--strictPort`, `--open [path]`, `--cors` | dev, preview | Win over `[server]` and `[preview]` |
