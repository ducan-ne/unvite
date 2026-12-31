import { env } from "cloudflare:workers"
import { createServerFn } from "@tanstack/react-start"
import { SECRET } from "./secret.server"
import { timing } from "./timing"

export const greet = createServerFn({ method: "POST" })
  .middleware([timing])
  .validator((name: string) => name)
  .handler(({ data, context }) => ({
    text: `${env.GREETING}, ${data}`,
    secretLength: SECRET.length,
    labelLength: context.labelLength,
  }))
