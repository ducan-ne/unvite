import "./main.css"
import { small } from "big-library/deep"
import { join } from "node:path"

declare const __FEATURE__: boolean

console.log(small, join, import.meta.env.VITE_NAME, import.meta.env.MODE)
if (__FEATURE__) console.log("hidden-feature")
console.log(Object.keys(import.meta.glob("./pages/*.ts")))
void import("./lazy").then(({ lazy }) => lazy())
