import "unvite:solid/client-setup";
import { hydrate } from "@solidjs/web";
import Root from "unvite:solid/root";
import App from "unvite:solid/app";

hydrate(() => <Root app={App} />, document);
