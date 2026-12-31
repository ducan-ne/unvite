// Writes the app that both tools build: one source, with a vite.config.ts and an unvite.toml.
import { mkdirSync, rmSync, writeFileSync } from "node:fs"
import { dirname, join } from "node:path"

export type Kind = "react" | "react-compiler" | "solid"

const PAGES = 20
const COLORS = ["sky", "rose", "amber", "emerald", "violet", "slate", "orange", "teal"]

const VERSIONS = {
  vite: { vite: "8.3.0", "@tailwindcss/vite": "4.3.5", tailwindcss: "4.3.5" },
  react: {
    react: "19.3.1",
    "react-dom": "19.3.1",
    "@vitejs/plugin-react": "6.1.1",
    "@tanstack/react-query": "^5",
    "lucide-react": "^1",
    motion: "^12",
    recharts: "^3",
  },
  solid: { "solid-js": "2.0.6", "@solidjs/web": "2.0.6", "@solidjs/vite-plugin": "3.0.1" },
}

export function writeApp(root: string, kind: Kind, components: number) {
  const solid = kind === "solid"
  const compiler = kind === "react-compiler"
  const perPage = Math.ceil(components / PAGES)
  const write = (path: string, text: string) => {
    mkdirSync(dirname(join(root, path)), { recursive: true })
    writeFileSync(join(root, path), text)
  }

  rmSync(join(root, "src"), { recursive: true, force: true })
  write(
    "package.json",
    JSON.stringify(
      {
        name: `bench-${kind}`,
        overrides: { rolldown: "1.2.8" },
        private: true,
        type: "module",
        dependencies: {
          ...VERSIONS.vite,
          ...(solid ? VERSIONS.solid : VERSIONS.react),
          ...(compiler && { "oxc-transform-react": "0.150.0" }),
        },
      },
      null,
      2,
    ),
  )
  write(
    "tsconfig.json",
    JSON.stringify({
      compilerOptions: {
        target: "esnext",
        module: "esnext",
        moduleResolution: "bundler",
        jsx: solid ? "preserve" : "react-jsx",
        ...(solid && { jsxImportSource: "@solidjs/web" }),
        strict: true,
        noEmit: true,
      },
      include: ["src"],
    }),
  )
  write(
    "vite.config.ts",
    `import { defineConfig } from "vite"
import tailwindcss from "@tailwindcss/vite"
import plugin from "${solid ? "@solidjs/vite-plugin" : "@vitejs/plugin-react"}"

export default defineConfig({
  plugins: [plugin(${compiler ? "{ compiler: true }" : ""}), tailwindcss()],
  experimental: { bundledDev: process.env.BUNDLED_DEV === "1" },
})
`,
  )
  const plugins = ["tailwindcss", ...(solid ? ["solid"] : []), ...(compiler ? ["react-compiler"] : [])]
  write("unvite.toml", `plugins = ${JSON.stringify(plugins)}\n`)
  write(
    "index.html",
    `<!doctype html>
<html lang="en">
  <head><meta charset="utf-8"><title>Bench</title></head>
  <body><div id="root"></div><script type="module" src="/src/main.tsx"></script></body>
</html>
`,
  )
  write("src/main.css", `@import "tailwindcss" source("./");\n`)
  write("src/main.tsx", solid ? SOLID_MAIN : REACT_MAIN)

  // Half of the pages are in the first load, the others are lazy.
  const numbers = Array.from({ length: PAGES }, (_, page) => page)
  const eager = numbers.filter((page) => page < PAGES / 2)
  const lazy = numbers.filter((page) => page >= PAGES / 2)
  write(
    "src/App.tsx",
    `import { ${solid ? "createSignal, lazy, Loading, Show" : "lazy, Suspense, useState"} } from "${solid ? "solid-js" : "react"}"
${solid ? "" : 'import { Charts } from "./Charts"\n'}${eager.map((page) => `import Page${page} from "./pages/Page${page}"`).join("\n")}
${lazy.map((page) => `const Page${page} = lazy(() => import("./pages/Page${page}"))`).join("\n")}

export function App() {
  const [open, setOpen] = ${solid ? "createSignal" : "useState"}(false)
  return (
    <main class${solid ? "" : "Name"}="mx-auto max-w-5xl p-8">
      <button type="button" onClick={() => setOpen(true)}>Open all</button>
      ${solid ? "" : "<Charts />"}
      ${eager.map((page) => `<Page${page} />`).join("\n      ")}
      ${solid ? "<Show when={open()}><Loading>" : "{open && <Suspense>"}
        ${lazy.map((page) => `<Page${page} />`).join("\n        ")}
      ${solid ? "</Loading></Show>" : "</Suspense>}"}
    </main>
  )
}
`,
  )
  if (!solid) write("src/Charts.tsx", CHARTS)

  for (const page of numbers) {
    const cards = Array.from({ length: perPage }, (_, index) => page * perPage + index)
    write(
      `src/pages/Page${page}.tsx`,
      `${cards.map((card) => `import { Card${card} } from "../cards/Card${card}"`).join("\n")}

export default function Page${page}() {
  return (
    <section class${solid ? "" : "Name"}="grid grid-cols-3 gap-${(page % 6) + 1}">
      ${cards.map((card) => `<Card${card} title="Card ${card}" />`).join("\n      ")}
    </section>
  )
}
`,
    )
    for (const card of cards) write(`src/cards/Card${card}.tsx`, solid ? solidCard(card) : reactCard(card))
  }
}

const REACT_MAIN = `import { createRoot } from "react-dom/client"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { App } from "./App"
import "./main.css"

createRoot(document.getElementById("root")!).render(
  <QueryClientProvider client={new QueryClient()}><App /></QueryClientProvider>,
)
`

const SOLID_MAIN = `import { render } from "@solidjs/web"
import { App } from "./App"
import "./main.css"

render(() => <App />, document.getElementById("root")!)
`

const CHARTS = `import { useQuery } from "@tanstack/react-query"
import { ChartLine } from "lucide-react"
import { motion } from "motion/react"
import { Line, LineChart, XAxis } from "recharts"

export function Charts() {
  const { data = [] } = useQuery({ queryKey: ["points"], queryFn: async () => [{ x: 1, y: 2 }, { x: 2, y: 5 }] })
  return (
    <motion.div animate={{ opacity: 1 }}>
      <ChartLine />
      <LineChart width={300} height={120} data={data}><XAxis dataKey="x" /><Line dataKey="y" /></LineChart>
    </motion.div>
  )
}
`

function style(card: number) {
  const color = COLORS[card % COLORS.length]
  return {
    box: `rounded-lg border border-${color}-${((card % 4) + 1) * 100} bg-${color}-50 p-${(card % 8) + 1} shadow-sm`,
    button: `mt-${card % 7} rounded px-3 py-1 text-white bg-${color}-${((card % 5) + 4) * 100} hover:bg-${color}-900`,
  }
}

function reactCard(card: number) {
  const { box, button } = style(card)
  return `import { useEffect, useMemo, useState } from "react"

type Item = { id: number; label: string; done: boolean }
export interface Card${card}Props { title: string; limit?: number }

const initial: Item[] = Array.from({ length: ${(card % 4) + 2} }, (_, id) => ({ id, label: \`Item \${id} of ${card}\`, done: id % 2 === 0 }))

export function Card${card}({ title, limit = 10 }: Card${card}Props) {
  const [items, setItems] = useState(initial)
  const [filter, setFilter] = useState("")
  const visible = useMemo(() => items.filter((item) => item.label.includes(filter)).slice(0, limit), [items, filter, limit])
  const done = visible.filter((item) => item.done).length

  useEffect(() => {
    if (done > limit) setFilter("")
  }, [done, limit])

  return (
    <article className="${box}">
      <h2 id="card-${card}" className="text-lg font-semibold">{title} version-0</h2>
      <input className="w-full border px-2" value={filter} onChange={(event) => setFilter(event.target.value)} />
      <ul className="space-y-1">
        {visible.map((item) => (
          <li key={item.id} className={item.done ? "line-through opacity-50" : "opacity-100"}>{item.label}</li>
        ))}
      </ul>
      {done > 0 ? <p className="text-sm">{done} done</p> : null}
      <button
        type="button"
        className="${button}"
        onClick={() => setItems((all) => [...all, { id: all.length, label: \`Item \${all.length}\`, done: false }])}
      >
        Add
      </button>
    </article>
  )
}
`
}

function solidCard(card: number) {
  const { box, button } = style(card)
  return `import { createMemo, createSignal, For, Show } from "solid-js"

type Item = { id: number; label: string; done: boolean }
export interface Card${card}Props { title: string; limit?: number }

const initial: Item[] = Array.from({ length: ${(card % 4) + 2} }, (_, id) => ({ id, label: \`Item \${id} of ${card}\`, done: id % 2 === 0 }))

export function Card${card}(props: Card${card}Props) {
  const [items, setItems] = createSignal(initial)
  const [filter, setFilter] = createSignal("")
  const visible = createMemo(() => items().filter((item) => item.label.includes(filter())).slice(0, props.limit ?? 10))
  const done = createMemo(() => visible().filter((item) => item.done).length)

  return (
    <article class="${box}">
      <h2 id="card-${card}" class="text-lg font-semibold">{props.title} version-0</h2>
      <input class="w-full border px-2" value={filter()} onInput={(event) => setFilter(event.currentTarget.value)} />
      <ul class="space-y-1">
        <For each={visible()}>
          {(item) => <li class={item.done ? "line-through opacity-50" : "opacity-100"}>{item.label}</li>}
        </For>
      </ul>
      <Show when={done() > 0}><p class="text-sm">{done()} done</p></Show>
      <button
        type="button"
        class="${button}"
        onClick={() => setItems((all) => [...all, { id: all.length, label: \`Item \${all.length}\`, done: false }])}
      >
        Add
      </button>
    </article>
  )
}
`
}
