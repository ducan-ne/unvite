import { startInstance } from "./start"

/** The middleware of the app's own instance, whose server part must not reach the browser. */
export const timing = startInstance.createMiddleware({ type: "function" }).server(async ({ next }) => {
  const label = "middleware-only-on-the-server"
  return next({ context: { labelLength: label.length } })
})
