import { createFileRoute, Link, notFound } from "@tanstack/react-router"
import { type PropsWithChildren, use } from "react"
import { docs, pageOf } from "@/docs"

const components = { Note: ({ children }: PropsWithChildren) => <aside>{children}</aside> }

export const Route = createFileRoute("/docs/$")({
  loader: async ({ params }) => {
    const doc = docs.find(({ slug }) => slug === (params._splat ?? ""))
    if (!doc) throw notFound()
    await pageOf(doc.file)
    return doc
  },
  head: ({ loaderData }) => ({ meta: [{ title: loaderData?.title }] }),
  component: Doc,
})

function Doc() {
  const page = pageOf(Route.useLoaderData().file)
  const Page = page instanceof Promise ? use(page) : page
  return (
    <div className="flex">
      <nav>
        {docs.map(({ slug, title }) => (
          <Link key={slug} to="/docs/$" params={{ _splat: slug }}>
            {title}
          </Link>
        ))}
      </nav>
      <main>
        <Page components={components} />
      </main>
    </div>
  )
}
