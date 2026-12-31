// The sources of a real app, each with server functions added, in one folder.
import { mkdirSync, rmSync } from "node:fs"
const [from, to] = process.argv.slice(2)
rmSync(to!, { recursive: true, force: true })
mkdirSync(`${to}/src`, { recursive: true })
await Bun.write(`${to}/package.json`, "{}")
await Bun.write(`${to}/src/builder.ts`, `import { createServerFn } from "@tanstack/react-start"
export const authed = createServerFn({ method: "POST" })
`)
const files = [...new Bun.Glob("{src,editor}/**/*.{ts,tsx}").scanSync(from!)].filter((f) => !/\.(d|unit|gen)\.tsx?$/.test(f)).sort()
let count = 0, bytes = 0
for (const file of files) {
  const code = await Bun.file(`${from}/${file}`).text()
  const name = `${String(count++).padStart(4, "0")}-${file.split("/").pop()}`
  const all = `import { createServerFn as makeFn } from "@tanstack/react-start"
import { authed as authedFn } from "./builder"
import { secretDb } from "./secret-db"
${code}
export const readThing = makeFn({ method: "GET" }).handler(async () => secretDb.query("read"))
export const writeThing = authedFn.validator((d: { id: string }) => d).handler(async ({ data }) => secretDb.query(data.id))
`
  bytes += all.length
  await Bun.write(`${to}/src/${name}`, all)
}
console.log(count, "files,", Math.round(bytes / 1024), "KB")
