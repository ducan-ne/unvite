import type { RequestEvent } from "@solidjs/web";

export default async (event: RequestEvent, next: () => Promise<Response>) => {
  const { pathname } = new URL(event.request.url);
  if (pathname === "/old") return Response.redirect(new URL("/about", event.request.url), 301);
  const response = await next();
  response.headers.set("x-frame-options", "DENY");
  return response;
};
