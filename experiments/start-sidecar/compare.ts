// Compares the output of two backends by meaning: the top-level statements, without format,
// comments and the order of imports.
import { parse } from "@babel/parser"
import { generate } from "@babel/generator"
import * as t from "@babel/types"
const [a, b] = process.argv.slice(2)
function statements(code: string, file: string) {
  const ast = parse(code, { sourceType: "module", plugins: file.endsWith("x") ? ["typescript", "jsx"] : ["typescript"] })
  t.traverseFast(ast, (node) => { delete node.extra; delete node.leadingComments; delete node.trailingComments; delete node.innerComments })
  return ast.program.body.flatMap((node) => {
    const text = generate(node, { compact: true, comments: false, jsescOption: { quotes: "double" } }).code
    return t.isEmptyStatement(node) ? [] : [text]
  })
}
for (const target of ["client", "ssr", "provider"]) {
  let same = 0
  const other: string[] = []
  for (const file of [...new Bun.Glob("*").scanSync(`${a}/${target}`)].sort()) {
    const [x, y] = await Promise.all([a, b].map(async (dir) => statements(await Bun.file(`${dir}/${target}/${file}`).text(), file)))
    const onlyA = x!.filter((s) => !y!.includes(s)), onlyB = y!.filter((s) => !x!.includes(s))
    if (onlyA.length + onlyB.length === 0) same++
    else other.push(`${file}\n   ts:   ${onlyA.map((s) => s.slice(0, 150)).slice(0, 3).join(" ⏎ ")}\n   rust: ${onlyB.map((s) => s.slice(0, 150)).slice(0, 3).join(" ⏎ ")}`)
  }
  console.log(`${target}: ${same} same, ${other.length} different`)
  await Bun.write(`${b}-${target}.diff`, other.join("\n"))
  console.log(other.slice(0, 5).join("\n"))
}
