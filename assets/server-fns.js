import { serverOnly } from "unvite:server-only-fns"

// The functions that the browser can call.
const fns = {}

export async function getServerFnById(id, access) {
  const fn = Object.hasOwn(fns, id) ? fns[id] : access?.origin === "server" ? serverOnly.get(id) : undefined
  if (!fn) throw new Error("Server function info not found for " + id)
  const [name, load] = fn
  return (await load())[name]
}
