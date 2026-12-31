import { createFileRoute, Outlet } from "@tanstack/react-router"

// The browser renders this page and those in it.
export const Route = createFileRoute("/app")({ ssr: false, component: App })

function App() {
  return (
    <main>
      <h1>The app of the browser</h1>
      <Outlet />
    </main>
  )
}
