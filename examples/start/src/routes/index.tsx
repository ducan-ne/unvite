import { createFileRoute } from "@tanstack/react-router"
import { createIsomorphicFn } from "@tanstack/react-start"
import { useState } from "react"
import { greet } from "@/greeting"

const side = createIsomorphicFn()
  .server(() => "made on the server")
  .client(() => "made in the browser")

export const Route = createFileRoute("/")({
  loader: async () => ({ greeting: await greet({ data: "loader" }), side: side() }),
  component: Home,
})

function Home() {
  const { greeting, side } = Route.useLoaderData()
  const [answer, setAnswer] = useState("nothing yet")
  return (
    <main>
      <h1 className="text-[31px]">{greeting.text}</h1>
      <p id="side">{side}</p>
      <button type="button" onClick={async () => setAnswer((await greet({ data: "click" })).text)}>
        Ask the server
      </button>
      <output>{answer}</output>
    </main>
  )
}
