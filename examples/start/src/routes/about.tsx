import { ClientOnly, createFileRoute, Link } from "@tanstack/react-router"
import { lazy, Suspense } from "react"
import "./about.css"

const Chart = lazy(() => import("@/chart"))

export const Route = createFileRoute("/about")({ component: About })

function About() {
  return (
    <main>
      <h1 className="about">About page</h1>
      <Suspense fallback="Loading">
        <Chart />
      </Suspense>
      <ClientOnly fallback={<p id="client">fallback of the server</p>}>
        <p id="client">only in the browser</p>
      </ClientOnly>
      {["first", "draft"].map((note) => (
        <Link key={note} to="/notes/$note" params={{ note }}>
          {note}
        </Link>
      ))}
    </main>
  )
}
