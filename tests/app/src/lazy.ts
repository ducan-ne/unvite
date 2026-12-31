import "./lazy.css"
import { shared } from "./pages/home"

export const lazy = () => console.log("lazy-chunk", shared)
