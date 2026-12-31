import { createHash } from "crypto"

declare const ROLE: string

export default {
  fetch: async () => {
    const { hello } = await import("./lazy")
    return new Response(hello(ROLE + createHash("md5").digest("hex")))
  },
}
