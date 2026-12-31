import { getRequestEvent, renderToStream } from "@solidjs/web";
import manifest from "unvite:solid/manifest";
import Root from "unvite:solid/root";
import App from "unvite:solid/app";
import setup from "unvite:solid/server-render-setup";

export async function render() {
  const event = getRequestEvent();
  const app = (await setup(event, App)) || App;
  const { nonce, request } = event;
  // A stream has `then`, which waits for its end.
  return {
    stream: renderToStream(() => <Root app={app} />, { manifest, nonce, signal: request.signal }),
  };
}
