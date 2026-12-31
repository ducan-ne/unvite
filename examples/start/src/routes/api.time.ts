import { createFileRoute } from "@tanstack/react-router"

export const Route = createFileRoute("/api/time")({
  server: { handlers: { GET: ({ request }) => Response.json({ path: new URL(request.url).pathname }) } },
})
