import { createFileRoute } from "@tanstack/react-router"

export const Route = createFileRoute("/app/settings")({ component: Settings })

function Settings() {
  return <p>The settings of the browser</p>
}
