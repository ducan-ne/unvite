declare module "cloudflare:workers" {
  export const env: { GREETING: string }
}

interface ImportMeta {
  glob<T>(pattern: string): Record<string, () => Promise<T>>
  glob<T>(pattern: string, options: { query: string; import: string; eager: true }): Record<string, T>
}

declare module "unvite:scripts" {
  const scripts: Record<string, string[]>
  export default scripts
}
declare module "*.css"
declare module "*.mdx" {
  import type { ComponentType, FunctionComponent } from "react"

  export const frontmatter: { title: string; description?: string; order: number }
  export const toc: { depth: number; id: string; title: string }[]
  const Page: FunctionComponent<{ components?: Record<string, ComponentType<any>> }>
  export default Page
}
declare module "*?url" {
  const url: string
  export default url
}
