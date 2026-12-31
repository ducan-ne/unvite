// Compares unvite with Vite: bun run.ts [--runs 10] [--starts 5] [--components 1000] [react react-compiler solid]
import { spawn, spawnSync, type ChildProcess } from "node:child_process"
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { cpus, loadavg } from "node:os"
import { join } from "node:path"
import { parseArgs } from "node:util"
import { gzipSync } from "node:zlib"
import { chromium, type Browser } from "playwright-core"
import { writeApp, type Kind } from "./app"

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    runs: { type: "string", default: "10" },
    starts: { type: "string", default: "5" },
    components: { type: "string", default: "1000" },
  },
})
const RUNS = Number(values.runs)
const STARTS = Number(values.starts)
const COMPONENTS = Number(values.components)
const KINDS = (positionals.length ? positionals : ["react", "react-compiler", "solid"]) as Kind[]
const PORT = 5199
const WORK = join(import.meta.dir, ".work")

type Tool = { name: string; command: string[]; env?: Record<string, string>; cache?: "cold" | "warm" }
const UNVITE = [process.env.UNVITE ?? "unvite"]
const VITE = ["node", "node_modules/vite/bin/vite.js"]

const BUILDS: Tool[] = [
  { name: "unvite", command: UNVITE },
  { name: "Vite", command: VITE },
]
const SERVERS: Tool[] = [
  { name: "unvite", command: UNVITE },
  { name: "Vite, first start", command: VITE, cache: "cold" },
  { name: "Vite, next starts", command: VITE, cache: "warm" },
  { name: "Vite, bundledDev", command: VITE, env: { BUNDLED_DEV: "1" } },
]

const median = (numbers: number[]) => numbers.toSorted((a, b) => a - b)[Math.floor(numbers.length / 2)]!
const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms))

function build(root: string, tool: Tool) {
  rmSync(join(root, "dist"), { recursive: true, force: true })
  const start = performance.now()
  const run = spawnSync("/usr/bin/time", ["-l", ...tool.command, "build"], { cwd: root, encoding: "utf8" })
  const time = performance.now() - start
  if (run.status !== 0) throw new Error(`${tool.name}: ${run.stdout}${run.stderr}`)
  const rss = Number(/(\d+)\s+maximum resident set size/.exec(run.stderr)![1]) / 2 ** 20
  return { time, rss }
}

function sizes(root: string) {
  const size = { js: 0, css: 0 }
  for (const file of readdirSync(join(root, "dist"), { recursive: true, encoding: "utf8" })) {
    const kind = file.endsWith(".js") ? "js" : file.endsWith(".css") ? "css" : undefined
    if (kind) size[kind] += gzipSync(readFileSync(join(root, "dist", file))).length / 1000
  }
  return size
}

async function answers() {
  while (!(await fetch(`http://127.0.0.1:${PORT}/`).catch(() => undefined))?.ok) await sleep(2)
}

function rssOf(server: ChildProcess) {
  const { stdout } = spawnSync("ps", ["-o", "rss=", "-p", String(server.pid)], { encoding: "utf8" })
  return Number(stdout) / 1024
}

async function serve(root: string, tool: Tool, browser: Browser) {
  if (tool.cache === "cold") rmSync(join(root, "node_modules/.vite"), { recursive: true, force: true })
  const file = join(root, "src/cards/Card7.tsx")
  const source = readFileSync(file, "utf8")
  const context = await browser.newContext()
  const page = await context.newPage()
  await page.addInitScript(() => {
    const observer = new MutationObserver(() => {
      if (document.getElementById("card-7")) {
        performance.mark("card-ready")
        observer.disconnect()
      }
    })
    observer.observe(document, { subtree: true, childList: true })
  })

  const [program, ...args] = tool.command
  const launched = Date.now()
  const server = spawn(program!, [...args, "--host", "127.0.0.1", "--port", String(PORT), "--strictPort"], {
    cwd: root,
    env: { ...process.env, ...tool.env },
    stdio: "ignore",
  })
  try {
    await answers()
    await page.goto(`http://127.0.0.1:${PORT}/`, { waitUntil: "commit" })
    await page.waitForSelector("#card-7", { state: "attached", timeout: 60_000 })
    const attached = await page.evaluate(
      () => performance.timeOrigin + performance.getEntriesByName("card-ready")[0]!.startTime,
    )
    const ready = attached - launched

    // An update counts only if the page did not load again.
    await sleep(500)
    await page.evaluate(() => ((window as any).same = true))
    const updates: number[] = []
    for (let version = 1; version <= 3; version++) {
      const seen = page.waitForFunction(
        (text) => document.querySelector("#card-7")?.textContent?.includes(text),
        `version-${version}`,
        { polling: "raf", timeout: 20_000 },
      )
      await sleep(300)
      const saved = performance.now()
      writeFileSync(file, source.replace("version-0", `version-${version}`))
      try {
        await seen
      } catch (error) {
        if (!(error instanceof Error) || error.name !== "TimeoutError") throw error
        console.warn(tool.name, "update timed out")
        return { ready, update: null, rss: rssOf(server) }
      }
      updates.push(performance.now() - saved)
    }
    if (!(await page.evaluate(() => (window as any).same))) return { ready, update: null, rss: rssOf(server) }
    return { ready, update: median(updates), rss: rssOf(server) }
  } finally {
    writeFileSync(file, source)
    const closed = new Promise((done) => server.once("exit", done))
    server.kill("SIGKILL")
    await closed
    await context.close()
  }
}

const browser = await chromium.launch()
const results: Record<string, unknown> = {
  cpu: cpus()[0]!.model,
  runs: RUNS,
  starts: STARTS,
  components: COMPONENTS,
  unvite: spawnSync(UNVITE[0]!, ["--version"], { encoding: "utf8" }).stdout.trim(),
}
console.log(results, "load", loadavg()[0]!.toFixed(1))

for (const kind of KINDS) {
  const root = join(WORK, kind)
  mkdirSync(root, { recursive: true })
  writeApp(root, kind, COMPONENTS)
  const install = spawnSync("bun", ["install"], { cwd: root, encoding: "utf8" })
  if (install.status !== 0) throw new Error(install.stderr)

  // The tools take turns, and the first round does not count.
  const builds = BUILDS.map((tool) => ({ tool, runs: [] as ReturnType<typeof build>[], size: { js: 0, css: 0 } }))
  for (let round = 0; round <= RUNS; round++) {
    for (const entry of builds) {
      const run = build(root, entry.tool)
      if (round > 0) entry.runs.push(run)
      entry.size = sizes(root)
    }
  }
  const buildTable = builds.map(({ tool, runs, size }) => ({
    tool: tool.name,
    "build ms": Math.round(median(runs.map((run) => run.time))),
    "min ms": Math.round(Math.min(...runs.map((run) => run.time))),
    "max ms": Math.round(Math.max(...runs.map((run) => run.time))),
    "rss MB": Math.round(median(runs.map((run) => run.rss))),
    "js kB gzip": Math.round(size.js),
    "css kB gzip": Number(size.css.toFixed(1)),
  }))
  console.log(`\n${kind}, load ${loadavg()[0]!.toFixed(1)}`)
  console.table(buildTable)

  const servers = SERVERS.map((tool) => ({ tool, runs: [] as Awaited<ReturnType<typeof serve>>[] }))
  for (let round = 0; round <= STARTS; round++) {
    for (const entry of servers) {
      const run = await serve(root, entry.tool, browser)
      if (round > 0) entry.runs.push(run)
    }
  }

  const devTable = servers.map(({ tool, runs }) => ({
    tool: tool.name,
    "page ms": Math.round(median(runs.map((run) => run.ready))),
    "min ms": Math.round(Math.min(...runs.map((run) => run.ready))),
    "max ms": Math.round(Math.max(...runs.map((run) => run.ready))),
    "update ms": runs.some((run) => run.update === null)
      ? null
      : Math.round(median(runs.map((run) => run.update!))),
    "rss MB": Math.round(median(runs.map((run) => run.rss))),
  }))
  console.table(devTable)
  results[kind] = { build: buildTable, dev: devTable }
}
await browser.close()
writeFileSync(join(WORK, `results-${COMPONENTS}.json`), JSON.stringify(results, null, 2))
