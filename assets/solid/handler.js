import {
  commitEventResponse,
  createRequestEvent,
  createSSRResponse,
  isResponseEnvelope,
  reportRequestFailure,
} from "@solidjs/web";
import { provideRequestEvent } from "@solidjs/web/storage";
import * as entry from "unvite:solid/entry-server";
import manifest from "unvite:solid/manifest";
import middleware from "unvite:solid/middleware";
import handleServerFunction from "unvite:solid/server-functions";

// The path that an entry of the app gives the script of the client, or null.
const CLIENT_SOURCE = __CLIENT_SOURCE__;
const RENDER_MODE = __RENDER_MODE__;
const PRERENDERER = __PRERENDERER__;

const clientEntry = "/" + manifest[manifest._entry].file;
const middlewares = [middleware].flat();
for (const run of middlewares) {
  if (typeof run !== "function") {
    throw new Error("start.middleware has to export a function, or an array of functions, as default");
  }
}

function runMiddleware(event, last) {
  let index = -1;
  const dispatch = async (i) => {
    if (i <= index) throw new Error("start.middleware calls next() twice");
    index = i;
    if (i === middlewares.length) return last();
    return middlewares[i](event, (request) => {
      if (request !== undefined) {
        throw new TypeError("start.middleware: next() takes nothing. Set event.request before it");
      }
      return dispatch(i + 1);
    });
  };
  return dispatch(0);
}

function renderModeOf(event) {
  // A file has to be whole.
  if (event.request.headers.get("user-agent") === PRERENDERER) return "async";
  const mode = event.renderMode ?? RENDER_MODE;
  if (mode !== "stream" && mode !== "async") {
    throw new Error(`event.renderMode is "stream" or "async", and not ${JSON.stringify(mode)}`);
  }
  return mode;
}

function nonceOf({ nonce }, kind) {
  if (nonce == null) return undefined;
  const own = typeof nonce === "string" ? nonce : nonce[kind];
  if (typeof own !== "string" && own !== false) {
    throw new Error("event.nonce is a string, or { script, style } with a string or false for each");
  }
  return own || undefined;
}

function nonceAttribute(nonce) {
  if (!nonce) return "";
  const value = nonce.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");
  return ` nonce="${value}"`;
}

/** Adds the script of the client to the page. */
function transformer(event) {
  const script = nonceAttribute(nonceOf(event, "script"));
  const style = nonceAttribute(nonceOf(event, "style"));
  let head = style && `<meta property="csp-nonce"${style}>`;
  if (!CLIENT_SOURCE) head += `<script type="module"${script} src="${clientEntry}" async></script>`;
  let isFirst = true;
  let hasHead = false;
  return (chunk) => {
    if (CLIENT_SOURCE) chunk = chunk.replaceAll(CLIENT_SOURCE, clientEntry);
    if (!hasHead && chunk.includes("</head>")) {
      hasHead = true;
      chunk = chunk.replace("</head>", () => head + "</head>");
    }
    if (isFirst) {
      isFirst = false;
      chunk = "<!DOCTYPE html>" + chunk;
    }
    return chunk;
  };
}

async function respond(event) {
  const answer = handleServerFunction(event);
  if (answer) return answer;
  const mode = renderModeOf(event);
  const nonce = nonceOf(event, "script");
  let result = entry.render(event.request, { clientEntry, nonce: event.nonce || undefined });
  const isStream = typeof result?.pipe === "function";
  if (!isStream && typeof result?.then === "function") result = await result;
  result = result?.stream ?? result;
  if (mode === "async" && typeof result?.then === "function") result = await result;
  if (result instanceof Response) return result;
  return createSSRResponse(result, event, {
    nonce: nonce || null,
    transformChunk: transformer(event),
  });
}

function fail(error, event) {
  const thrown = isResponseEnvelope(error) ? error.response : error;
  if (thrown instanceof Response && thrown.status !== 0) return thrown;
  reportRequestFailure(error, event);
  return new Response(null, { status: 500 });
}

export async function handleRequest(request, options = {}) {
  const event = createRequestEvent(request, options.event);
  const response = await provideRequestEvent(event, async () => {
    try {
      return await runMiddleware(event, () => respond(event));
    } catch (error) {
      return fail(error, event);
    }
  });
  return commitEventResponse(response, event);
}

export default { fetch: (request) => handleRequest(request) };
