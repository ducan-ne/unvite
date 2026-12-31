import { Loading, Show, createMemo, createSignal, lazy } from "solid-js";
import { getRequestEvent, isServer } from "@solidjs/web";
import { Counter } from "./Counter";
import { Greeting } from "./Greeting";
import "./app.css";

const Chart = lazy(() => import("./Chart"));

function pathname() {
  return isServer ? new URL(getRequestEvent()!.request.url).pathname : location.pathname;
}

export default function App() {
  const [path] = createSignal(pathname());
  const isAbout = createMemo(() => path() === "/about");
  return (
    <main>
      <h1>{isAbout() ? "About" : "Home"}</h1>
      <Counter />
      <Loading fallback={<p>Loading the chart</p>}>
        <Chart />
      </Loading>
      <Show when={!isAbout()}>
        <Loading fallback={<p>Loading the greeting</p>}>
          <Greeting />
        </Loading>
      </Show>
    </main>
  );
}
