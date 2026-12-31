import { createFileRoute } from "@tanstack/react-router"
import { visits } from "@/visits"

export const Route = createFileRoute("/api/visits")({
  server: { handlers: { GET: async () => Response.json(await visits()) } },
})
