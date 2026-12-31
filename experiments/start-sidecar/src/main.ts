// TanStack Start's compiler behind stdin and stdout: one JSON message a line. The host resolves and
// reads the modules, so this process knows nothing of the bundler.
import { StartCompiler, detectKindsInCode } from "../node_modules/@tanstack/start-plugin-core/dist/esm/start-compiler/compiler.js"
import { createStartCompiler, mergeServerFnsById } from "../node_modules/@tanstack/start-plugin-core/dist/esm/start-compiler/host.js"

type Env = "client" | "server"
type Compile = { id: number; env: Env; file: string; code: string }
type Reply = { reply: number; value: string | null }

const root = process.argv[2]!
type ServerFns = Parameters<typeof mergeServerFnsById>[0]
const serverFns: ServerFns = {}
const waiting = new Map<number, (value: string | null) => void>()
const compilers = new Map<Env, StartCompiler>()
let calls = 0
let out: string[] = []

/** Messages of one tick leave in one write. */
function send(message: object) {
  if (out.length === 0) queueMicrotask(flush)
  out.push(JSON.stringify(message))
}
function flush() {
  process.stdout.write(out.join("\n") + "\n")
  out = []
}

function ask(message: object) {
  const call = ++calls
  return new Promise<string | null>((resolve) => {
    waiting.set(call, resolve)
    send({ call, ...message })
  })
}

function compilerOf(env: Env): StartCompiler {
  const known = compilers.get(env)
  if (known) return known
  const compiler: StartCompiler = createStartCompiler({
    env,
    envName: env === "client" ? "client" : "ssr",
    root,
    mode: "build",
    framework: "react",
    providerEnvName: "ssr",
    onServerFnsById: (found: ServerFns) => mergeServerFnsById(serverFns, found),
    getKnownServerFns: () => serverFns,
    resolveId: (resolve: string, importer?: string) => ask({ resolve, importer }),
    loadModule: async (id: string) => {
      const code = await ask({ load: id })
      if (code !== null) compiler.ingestModule({ code, id })
    },
  })
  compilers.set(env, compiler)
  return compiler
}

async function compile({ id, env, file, code }: Compile) {
  try {
    const detectedKinds = detectKindsInCode(code, env)
    const result = await compilerOf(env).compile({ id: file, code, detectedKinds })
    send({ id, code: result?.code ?? null })
  } catch (error) {
    send({ id, error: String(error) })
  }
}

send({ ready: true })
const decoder = new TextDecoder()
let rest = ""
for await (const chunk of Bun.stdin.stream()) {
  const lines = (rest + decoder.decode(chunk, { stream: true })).split("\n")
  rest = lines.pop()!
  for (const line of lines) {
    const message = JSON.parse(line) as Compile | Reply
    if ("reply" in message) {
      waiting.get(message.reply)!(message.value)
      waiting.delete(message.reply)
    } else {
      void compile(message)
    }
  }
}
