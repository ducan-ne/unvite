import { createFileRoute, notFound } from "@tanstack/react-router"
import { createServerFn } from "@tanstack/react-start"
import { getRequestUrl } from "@tanstack/react-start/server"

const NOTES: Record<string, string> = { first: "The first note", draft: "Not for search engines" }

const readNote = createServerFn()
  .validator((note: string) => note)
  .handler(({ data }) => {
    const text = NOTES[data]
    if (!text) throw notFound()
    return { text, url: getRequestUrl().href }
  })

export const Route = createFileRoute("/notes/$note")({
  loader: ({ params }) => readNote({ data: params.note }),
  head: ({ loaderData, params }) => ({
    meta: [
      { property: "article:modified_time", content: "2026-12-01" },
      ...(params.note === "draft" ? [{ name: "robots", content: "noindex" }] : []),
    ],
    links: [{ rel: "canonical", href: loaderData?.url }],
  }),
  component: Note,
})

function Note() {
  return <h1>{Route.useLoaderData().text}</h1>
}
