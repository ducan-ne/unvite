# Plugins

```toml
plugins = [
  "tanstack-router",
  { use = "react-compiler", exclude = ["src/editor"] },
  "./plugins/yaml.lua",
]
```

The list says which plugins run. A string is enough, and `{ use = "…", … }` gives options. A name that is not known, or an option that is not known to a built-in plugin, stops the build.

The Lua plugins see the code first, in the order of the list. The built-in ones run after them in an order of their own.

## Built-in plugins

**`tanstack-router`** generates the route tree and gives the component of each route a lazy chunk. Its options are those of `tsr.config.json`, if the app has one.

**`tanstack-start`** builds an app that renders on a Cloudflare Worker, and includes `tanstack-router`. The next section describes it.

**`solid`** compiles the components of Solid 2, and not those of React. A section below describes it.

**`tailwindcss`** builds the stylesheets that import Tailwind CSS 4. It reads the class names of all the files in the root of the app. Change that in the stylesheet: `@source "../package"` adds a folder, `source("./src")` or `source(none)` on the import replaces the root. JavaScript plugins (`@plugin`, `@config`) do not work.

**`react-compiler`** runs on every `.tsx` and `.jsx` file outside `node_modules`, also on those of other packages in a monorepo. `include` and `exclude` are lists of folders.

**`mdx`** makes a React component of each `.mdx` file. A section below describes it.

**`svgr`** makes a React component of an SVG file: `import Logo from "./logo.svg?react"`. Its props go to `<svg>`.

**`solid-svg`** makes a component of Solid of an SVG file: `import Logo from "./logo.svg?component-solid"`. Its props go to `<svg>`. An import without the query gives the URL.

**`stylex`** compiles [StyleX](https://stylexjs.com), with the Rust compiler of `@stylexswc/unplugin`. It has no options:

- The rules of the whole app are in the stylesheet of the page, after the other CSS. They need no `@stylex;` in a stylesheet.
- The files with variables (`*.stylex.ts`) are found as each other import is: by `resolve.alias`, the `paths` of the tsconfig or the name of a package.
- The dev server gives the classes readable names, and updates the rules in the page without a reload.

**`css-injected-by-js`** puts the stylesheet of each chunk in its script, so that the build has no CSS files.

**`singlefile`** puts the script, the stylesheet and the files of the page into it, for a place that takes one HTML file, such as a plugin of Figma. Lazy parts are in the script too. The app has one page. The files of `publicDir`, the icons of the page, an import with `?url` or `?no-inline` and web workers without `?worker&inline` stay files. The dev server works as without the plugin.

**`static-copy`** gives the build and the dev server files of other folders:

```toml
plugins = [{ use = "static-copy", targets = [
  { src = "node_modules/pdfjs-dist/cmaps/*", dest = "cmaps" },
  { src = "node_modules/viewer", dest = ".", rename = "viewer" },
] }]
```

`src` is a file, a folder or a pattern from the root, and `dest` a folder of the build. A pattern puts all its files right in `dest`.

**`basic-ssl`** gives the dev server and the preview HTTPS, with a certificate that the browser does not know. It stays in `node_modules/.unvite` for a month.

## TanStack Start

The entries are those of Start: `src/router.tsx` is required, `src/start.ts`, `src/client.tsx` and `src/server.ts` are optional. There is no `index.html`, so `html.head` and the Lua hook `html` stop the build.

| Output | |
|---|---|
| `dist/client` | The files for the browser, with those of `public/` |
| `dist/server/index.js` | The Worker: an ES module with the exports of the server entry |

Its sides are the environments `client` and `ssr` of `unvite.toml`. `resolve.conditions` and `resolve.mainFields` at the top of the file are for the browser: the Worker has its own in `ssr`.

unvite makes no configuration for the deployment. The `wrangler.jsonc` of the app points to the output, and `no_bundle` keeps wrangler from bundling it again:

```jsonc
{
  "main": "dist/server/index.js",
  "assets": { "directory": "dist/client" },
  "compatibility_flags": ["nodejs_compat"],
  "no_bundle": true,
  "rules": [{ "type": "ESModule", "globs": ["**/*.js"] }],
}
```

A server function that only the server calls has no address: a request for it fails. Code for one side in the other is an error, if the build keeps it: a file named `*.server.*` or `*.client.*`, a file that imports `@tanstack/react-start/server-only` or `client-only`, and Start's own server in the browser.

The React Compiler runs on the code for the browser only.

### Scripts of a page

A page that only the server renders needs no React in the browser. Its scripts are the `input` of `client`, as files or patterns:

```toml
[environments.client]
input = "src/scripts/**/*.ts"
```

The module `unvite:scripts` has their URLs on the server: `{ "src/scripts/copy.ts": ["/assets/copy.js", …] }`, the script first, then the chunks that it imports. Put the first in a `<script type="module">` and the others in `<link rel="modulepreload">`. Such a script runs before `DOMContentLoaded`, so it does not lose an early click.

### Pages that only the browser renders

`ssr: false` in the options of a route keeps its component, and those of the routes in it, out of the Worker. It has to be written as `false`: unvite reads it from the code.

Such pages can share one file, as in the SPA mode of Start:

```toml
[prerender]
origin = "https://example.com"
shell = "/dashboard"
```

The build asks the Worker for this path and writes the root route without the page in it to `dist/client/_shell.html`. It starts on any address, because the router in the browser finds the page. The app decides who gets it, for example in a middleware of the route:

```ts
server: { middleware: [createMiddleware().server(({ context, next }) =>
  // The build itself needs the page.
  context.env.TSS_PRERENDERING ? next() : context.env.ASSETS.fetch(new URL("/_shell", origin))
)] }
```

`html.serviceWorker` works with a shell: `__REVISION__` is its hash.

### Prerendering

```toml
[prerender]
origin = "https://example.com"
pages = ["/", "/about", "/blog/*"]
```

After the build, unvite runs the Worker with the `wrangler dev` of the app, or with `server`, and writes the answer for each page to `dist/client`. Cloudflare serves these files without a start of the Worker.

- **`shell`**: see above. `pages` can be left out then.
- **`pages`**: only the pages in the list, so one that needs a session never becomes a file by accident. A path with `*` stands for the pages of that form that another prerendered page links to: `/blog/*`, or `/docs/**` for all the folders. Any other path must answer with status 200, or the build stops.
- **`origin`**: the address that the app sees in its requests, and the one in the sitemap.
- **`server`**: a command instead of `wrangler dev`, for an app that does not have wrangler. It serves the build, `dist/client` and `dist/server/index.js`, on `http://127.0.0.1:$PORT` until it gets SIGTERM. Give the Worker the variable `TSS_PRERENDERING` with `true`.
- **Files**: `/about` becomes `about.html`, which Cloudflare serves at `/about` without a redirect. `/docs/` becomes `docs/index.html`. A path that does not answer with HTML, such as `/rss.xml`, keeps its name.
- **`sitemap.xml`** has the prerendered pages, without those with `<meta name="robots" content="noindex">`. The Lua hook [`sitemap`](#sitemap) changes it. An app can also have its own, as a file in `public/` or as a route `/sitemap.xml` in `pages`: unvite then writes none. Name the sitemap in `public/robots.txt`.

A file has none of the headers that the Worker or a middleware sets, such as `Content-Security-Policy`: put them in `public/_headers`. A policy with a nonce does not work for them, because the nonce would never change. `assets.run_worker_first` must not have these paths, or the Worker renders them again.

The bindings are those of `wrangler dev`: local data, unless a binding has `remote = true`. `CLOUDFLARE_ENV` chooses the environment.

### Limits

Not supported: server components, `<Hydrate when>`, inline CSS.

## Solid

```toml
plugins = ["solid"]
```

This is what [`@solidjs/vite-plugin`](https://github.com/solidjs/solid-vite-plugin) does for an app with an `index.html`: JSX, updates of the components in the page, one copy of `solid-js` and `@solidjs/web`, and packages with a `solid` condition. An update of a component starts its state again. `tsconfig.json` has `"jsx": "preserve"` and `"jsxImportSource": "@solidjs/web"`.

The plugins for React stop such an app: `tanstack-router`, `tanstack-start`, `react-compiler`, `mdx` and `svgr`.

An app can have components of React next to those of Solid, such as those of a package: `{ use = "solid", exclude = ["../engine"] }`. They are compiled as the `tsconfig.json` of their folder says: `"jsx": "react-jsx"`.

### On a server

```toml
plugins = [{ use = "solid", ssr = true, start = { middleware = "src/middleware.ts" } }]
```

`start = true` takes the defaults. The output is that of [TanStack Start](#tanstack-start), `dist/client` and the Worker `dist/server/index.js`, with the same `wrangler.jsonc` and the same limit: there is no dev server, so use `unvite build` and `wrangler dev`. `[prerender]` works, without a `shell`.

The app is `src/App.tsx`. `src/Document.tsx` is optional: it renders `<html>` with `<HydrationScript />` in `<head>`, and gets the app as `props.children`. An app can also have both entries itself, as `src/entry-server.tsx` with `render(request, { clientEntry, nonce })` and `src/entry-client.tsx`.

| Key of `start` | As in `@solidjs/vite-plugin` |
|---|---|
| `app`, `document` | Other files for the two above |
| `middleware` | Exports `(event, next) => Response`, or an array of them. It can set `event.nonce` and `event.renderMode` before `next()` |
| `serverRenderSetup` | Exports `(event, App) => Component \| void`, which runs before each page |
| `clientSetup` | Runs in the browser before the app |
| `renderMode` | `stream`, or `async` for a page that comes when all of it is ready. A prerendered page is always `async` |
| `productionErrorBoundary` | `false` gives an error of a component to the middleware, in place of a page with status 500 |

A function with `"use server"` runs on the Worker, at `/_server`. There is no option for it. The bindings are in `env` of `cloudflare:workers`.

Not supported: TSRX, server components, `start` without `ssr`, and a relative URL in JSX such as `<img src="./logo.png">`: import the file.

## MDX

```tsx
import Page, { frontmatter, toc } from "../content/intro.mdx"

<Page components={{ Card, pre: CodeBlock }} />
```

| Export | |
|---|---|
| `default` | The component. `components` has the ones that the page uses without an import, and replaces elements such as `a` or `pre` |
| `frontmatter` | The YAML at the start of the file |
| `toc` | The headings: `{ depth, id, title }`. The element of each has the `id`, made as on GitHub |

A page is Markdown as on GitHub, with tables, task lists and footnotes. Plugins of remark and rehype do not work. The React Compiler does not run on pages.

`intro.mdx?meta` has no component, so a list of all pages does not load their text:

```ts
const pages = import.meta.glob("../content/**/*.mdx")
const titles = import.meta.glob("../content/**/*.mdx", { query: "?meta", import: "frontmatter", eager: true })
```

It has `frontmatter` and `toc`. `intro.mdx?sections` is for a search: its `default` is the text from each heading to the next one, as `{ id, title, text }`. Import it with `import()` or from a module that is loaded when somebody searches, because it is as long as the page.

**Code blocks** have their colors from the build, as HTML in `<code>` with a `<span class="line">` for each line. `<pre>` gets `data-language`, and in `data-meta` what follows the language, such as `title="app.ts"`. The background is up to the app. Without a language, and with `mermaid`, the code stays as it is.

`{ use = "mdx", themes = ["github-light-default", "github-dark-default"] }` has the themes: one, or a light and a dark one. Two of them need `color-scheme: light dark` in the stylesheet, or one of both to choose. [giallo](https://github.com/getzola/giallo#built-in) has the list of themes and languages.

The Markdown is that of GitHub, with curly quotes and dashes for straight ones. `$` is a dollar: there is no math.

A Lua plugin gets the source of a page before the component is made. A `filter` such as `[[\.mdx(\?\w+)?$]]` also has the page of `?meta` and `?sections`.

[examples/start](../examples/start) has docs with these parts.

## Lua plugins

A plugin is a Lua 5.4 file that returns a table of hooks, all optional:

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

A plugin with options returns a function that gets them: `return function(options) return { … } end`. An option can have a variable of the environment: `{ use = "./plugins/manifest.lua", origin = "${ORIGIN}" }`.

| Hook | Runs | Returns |
|---|---|---|
| `setup(ctx)` | Once, before the build | What the other hooks find in `ctx.data` |
| `transform` | For each file that matches, on each side of an app with a server | |
| `html(ctx, html, name)` | On each final HTML file of a SPA. `name` is its path, such as `index.html` | The new HTML, or `nil` |
| `sitemap(ctx, pages)` | On the pages of `sitemap.xml`, if the app has [`[prerender]`](#prerendering) | Another list, or `nil` for the edited `pages` |
| `finish(ctx, files)` | Once, after all is written. `files` has the names in the output folder, without those of `public/` | |

`transform` is a table:

| Key | |
|---|---|
| `filter` | A regular expression for the absolute path. Required |
| `contains` | A text that the file must have |
| `run(ctx, code, path)` | Edits `code` |

unvite checks `filter` and `contains` without Lua, so a narrow filter costs nothing for the other files. Stylesheets and files that are imported with `?url` or `?raw` do not reach `transform`.

### sitemap

```lua
-- plugins/sitemap.lua: dates from the pages, and a page that the Worker renders
return {
  sitemap = function(ctx, pages)
    for _, page in ipairs(pages) do
      page.lastmod = page.html:match('property="article:modified_time" content="([^"]+)"')
    end
    table.insert(pages, { path = "/pricing", alternates = { vi = "/vi/pricing" } })
  end,
}
```

| Key of a page | |
|---|---|
| `path` | From the origin. Required |
| `html` | The prerendered page, to read only |
| `lastmod` | `2026-12-31`, or with a time and a zone |
| `alternates` | The page in other languages: a path or a URL for each language |
| `changefreq`, `priority` | Google ignores both |

### ctx

| | In | |
|---|---|---|
| `root`, `out_dir`, `mode` | all | Absolute paths, and the `--mode` |
| `data` | all but `setup` | What `setup` returned |
| `read(path)` | all | The text of a file. A path is relative to the root. On the dev server, a change of a file that `transform` reads runs it again |
| `run(command)` | all | Runs a command in the root and returns what it prints. See below |
| `warn(text)` | all | Prints a warning |
| `define(name, value)` | `setup` | A constant of the code |
| `write(path, text)` | `setup`, `finish` | Writes a file |
| `emit(name, text)` | `transform` | Adds a file to the build and returns its URL |

`run` takes a line for the shell, or a list with a program and its arguments. Use the list for a path: the shell changes one such as `posts.$id.tsx`. A command that fails stops the build.

```lua
local commit = ctx.run("git rev-parse HEAD | cut -c1-8")
local date = ctx.run({ "git", "log", "-1", "--format=%cI", "--", file })
```

A command in `transform` runs for each file: run it in `setup` if one time is enough.

### code

| | |
|---|---|
| `text` | The source |
| `find(what)` | The matches: `{ text = "…", "group 1", "group 2" }`. A group that is not in the match is `false` |
| `replace(what, with)` | Replaces every match and returns how many. `with` is a string, or a function that gets the match and returns a string, or `nil` to keep it |
| `prepend(text)`, `append(text)` | Adds text at the start or the end |

`what` is a string, which is not a pattern, or `re("…")`. The edits keep the sourcemap right. All of them are in terms of `code.text`: an edit does not see the ones before it, and two that change the same text are an error.

### Libraries

| | |
|---|---|
| `json.decode(text)`, `json.encode(value)` | The keys of `encode` are sorted |
| `yaml.decode(text)` | |
| `re(pattern)` | A regular expression of the [`regex`](https://docs.rs/regex/latest/regex/#syntax) crate, with `test(text)`, `find(text)` and `replace(text, with)`. Write it as `[[\d+]]` |
| `path.join(…)`, `path.dirname`, `path.basename`, `path.extname` | `extname` has no dot |

The standard library of Lua is there too.

### Rules

- Files are transformed in parallel, each thread with a Lua state of its own. A hook cannot set a global, and a `local` outside a hook is not shared between files. Share data through what `setup` returns, and do not change it.
- `pairs` has no fixed order, so two builds can differ. Sort the keys before you write code from them.
- `error("…")` stops the build and names the plugin, the file and the line.
- On the dev server `setup` runs when it starts, `transform` when a file changes, and `html` when a page loads. `sitemap` and `finish` run in the build only.
