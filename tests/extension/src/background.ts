import { origin } from "./shared"

console.log("the background", origin)
void import("./later").then(({ later }) => later())
