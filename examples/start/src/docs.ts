import type Page from "*.mdx"
import type { frontmatter } from "*.mdx"

const FOLDER = "../content"
const files = import.meta.glob<{ default: typeof Page }>("../content/**/*.mdx")
const titles = import.meta.glob<typeof frontmatter>("../content/**/*.mdx", {
  query: "?meta",
  import: "frontmatter",
  eager: true,
})

const slugOf = (file: string) => file.slice(FOLDER.length + 1).replace(/(^|\/)index\.mdx$|\.mdx$/, "")

export const docs = Object.entries(titles)
  .map(([file, meta]) => ({ ...meta, file, slug: slugOf(file) }))
  .sort((one, other) => one.order - other.order)

const pages = new Map<string, typeof Page | Promise<typeof Page>>()

/** The page of a file, or the same promise of it each time: a page that is loaded is drawn at once, before the router scrolls. */
export function pageOf(file: string) {
  const known = pages.get(file)
  if (known) return known
  const loading = files[file]!().then((module) => {
    pages.set(file, module.default)
    return module.default
  })
  pages.set(file, loading)
  return loading
}
