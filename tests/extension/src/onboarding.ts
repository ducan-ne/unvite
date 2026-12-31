import { origin } from "./shared"

console.log("the onboarding page", origin)
document.onclick = () => import("./panel").then(({ open }) => open())
