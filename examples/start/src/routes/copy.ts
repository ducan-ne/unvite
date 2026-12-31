import { createFileRoute } from "@tanstack/react-router"
import scripts from "unvite:scripts"

// A page without React in the browser.
export const Route = createFileRoute("/copy")({
  server: {
    handlers: {
      GET: () => {
        const [src] = scripts["src/scripts/copy.ts"]!
        const page = `<meta name="robots" content="noindex"><button data-copy>Copy</button>
<script type="module" src="${src}"></script>`
        return new Response(page, { headers: { "content-type": "text/html" } })
      },
    },
  },
})
