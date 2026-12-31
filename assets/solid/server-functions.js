import {
  configureServerFunctionsServer,
  handleServerFunctionRequest,
} from "@solidjs/web/server-functions";
import { provideRequestEvent } from "@solidjs/web/storage";
import "unvite:solid/server-function-modules";

const ENDPOINT = "/_server";

// It signs what a form without JavaScript gets back.
globalThis.__SOLID_SECRET__ ??= __SECRET__;
configureServerFunctionsServer({ provideEvent: provideRequestEvent, endpoint: ENDPOINT });

export default function handle(event) {
  const { pathname } = new URL(event.request.url);
  if (pathname === ENDPOINT || pathname.startsWith(ENDPOINT + "/")) {
    return handleServerFunctionRequest(event.request, {
      provideEvent: provideRequestEvent,
      createEvent: () => event,
    });
  }
}
