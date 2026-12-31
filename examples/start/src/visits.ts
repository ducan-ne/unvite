import { createServerFn } from "@tanstack/react-start"

/** Only the server calls it, so the browser must not be able to. */
export const visits = createServerFn().handler(() => ({ visits: 42 }))
