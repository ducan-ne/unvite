# <img src="docs/assets/unvite.svg" alt="" width="38" align="top"> unvite

**A lightweight alternative to Vite for React and Solid 2.**

unvite packs a dev server and a production build tool into one native binary. It’s written in Rust and built on [Rolldown](https://rolldown.rs). No Node.js runtime required.

We use unvite to build the [Bannerify](https://bannerify.co) dashboard, website and docs. The dashboard’s 10,600 modules build in **0.93 seconds** with **71% less peak memory** than Vite 8.3.0 in our benchmark.

[Get started](#getting-started) · [Migrate from Vite](#migrating-from-vite) · [Configuration](docs/config.md) · [Plugins](docs/plugins.md)

## Benchmarks

![Bannerify build time and peak RSS for unvite vs Vite: 0.93 vs 2.65 seconds and 573 vs 1,989 MiB. T3 Code: 3.34 vs 9.08 seconds and 2,161 vs 6,292 MiB.](docs/assets/builds.svg)

We compared unvite with Vite 8.3.0 on an M1 Pro and report the fastest build and median peak memory across eight runs per tool. Both T3 Code builds omit the app’s custom plugins. [See the methodology, dev server results and where Vite wins](bench/README.md).

## Getting started

Install on Apple silicon Macs or x86-64 Linux with glibc.

```sh
curl -fsSL https://raw.githubusercontent.com/ducan-ne/unvite/main/install.sh | sh
```

The installer verifies the download and puts `unvite` in `~/.local/bin`. Add that directory to your `PATH` if needed. You can also [download a release](https://github.com/ducan-ne/unvite/releases/latest) or build from source with [Rust](https://rustup.rs) 1.100 or newer.

```sh
cargo install --locked --git https://github.com/ducan-ne/unvite unvite
```

In an existing React app with dependencies installed, run these commands from the directory containing `index.html`. A basic React app needs no configuration.

```sh
unvite          # Start the dev server
unvite build    # Build for production in dist/
unvite preview  # Serve the production build locally
```

For Solid 2, create `unvite.toml` next to `index.html`.

```toml
plugins = ["solid"]
```

## Migrating from Vite

unvite uses Vite’s HMR client and supports `import.meta.hot`, `import.meta.env`, `import.meta.glob` and the error overlay. TypeScript, JSX, React Refresh, CSS modules, Sass, tsconfig paths, web workers and `.env` files work out of the box.

Move supported options from `vite.config.ts` to `unvite.toml`. For example, a React app with Tailwind CSS 4, the React Compiler and an API proxy can use this config.

```toml
#:schema https://raw.githubusercontent.com/ducan-ne/unvite/main/unvite.schema.json
plugins = ["tailwindcss", "react-compiler"]

[resolve.alias]
"@" = "./src"

[server.proxy]
"/api" = "http://localhost:8787"
```

### Built-in plugins

Enable plugins by name. They ship with the binary, so there are no separate plugin packages to install. unvite can’t run JavaScript plugins directly.

| `vite.config.ts` | `unvite.toml` |
|---|---|
| `@vitejs/plugin-react`, `vite-tsconfig-paths` | Always on |
| `react({ compiler: true })` | `"react-compiler"` |
| `@solidjs/vite-plugin` | `"solid"` |
| `@tailwindcss/vite` | `"tailwindcss"` |
| `@tanstack/router-plugin`, `@tanstack/react-start` | `"tanstack-router"`, `"tanstack-start"` |
| `@stylexswc/unplugin` | `"stylex"` |
| `@mdx-js/rollup` | `"mdx"` |
| `vite-plugin-svgr` | `"svgr"`, and `"solid-svg"` for Solid |
| `vite-plugin-singlefile` | `"singlefile"` |
| `vite-plugin-static-copy` | `"static-copy"` |
| `vite-plugin-css-injected-by-js` | `"css-injected-by-js"` |
| `@vitejs/plugin-basic-ssl` | `"basic-ssl"` |
| Custom plugin | [A Lua file](docs/plugins.md#lua-plugins) |
| `build`, `resolve`, `server`, `define`, … | See [docs/config.md](docs/config.md) |

## Supported environments

| Application | Dev server | Build |
|---|---|---|
| React or Solid 2, single or multiple pages | Yes | Yes |
| [TanStack Start](docs/plugins.md#tanstack-start) on a Cloudflare Worker, with prerendering | No | Yes |
| [Solid 2 with SSR](docs/plugins.md#on-a-server) and server functions on a Cloudflare Worker | No | Yes |
| [Browser extensions, Workers without pages, scripts for other pages](docs/config.md#environments) | No | Yes |

For server-rendered apps, use `unvite build` followed by `wrangler dev`. Prerendering also requires Wrangler.

Explore the [TanStack Start](examples/start), [Solid 2](examples/solid) and [Solid SSR](examples/solid-start) examples.

## Writing a Lua plugin

This transform lets you import YAML files as JavaScript objects. Save it as `plugins/yaml.lua` and enable it in `unvite.toml`.

```lua
-- plugins/yaml.lua: import data from "./data.yaml"
return {
  transform = {
    filter = [[\.yaml$]],
    run = function(ctx, code)
      code:replace(code.text, "export default " .. json.encode(yaml.decode(code.text)))
    end,
  },
}
```

```toml
plugins = ["tailwindcss", "./plugins/yaml.lua"]
```

[Explore the Lua plugin API](docs/plugins.md#lua-plugins).

## Limitations

- React and Solid 2 are the supported frameworks. Server rendering targets Cloudflare Workers.
- JavaScript plugins for Vite, Rollup and PostCSS, including Tailwind’s `@plugin` and `@config`, are unsupported.
- Less, Stylus, `build.lib` and legacy browser transforms are unsupported.
- Vitest needs its own `vite.config.ts`.

## Documentation

- [Configuration and CLI](docs/config.md)
- [Built-in plugins and Lua API](docs/plugins.md)
- [Benchmarks](bench/README.md)
- [Contributing](CONTRIBUTING.md)

## Acknowledgements

[Rolldown](https://github.com/rolldown/rolldown) and [Oxc](https://github.com/oxc-project/oxc) handle bundling, compilation and minification. [Vite](https://github.com/vitejs/vite) provides the dev client. [Lightning CSS](https://github.com/parcel-bundler/lightningcss) and [grass](https://github.com/connorskees/grass) process stylesheets.

Thanks to [oj](https://github.com/lovablelabs/oj) for the Rust ports of TanStack’s compilers and `import.meta.glob`, [Solid](https://github.com/solidjs/solid) and [StyleX](https://github.com/Dwlad90/stylex-swc-plugin) for their compilers, [Sätteri](https://crates.io/crates/satteri-parser) for MDX parsing and [giallo](https://github.com/getzola/giallo) for syntax highlighting.

## License

[MIT](LICENSE). The [dev client](assets/dev/LICENSE) and [Solid assets](assets/solid/LICENSE) include their own license notices.
