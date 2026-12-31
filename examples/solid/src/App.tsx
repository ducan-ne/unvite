import { For, Loading, Show, createSignal, lazy } from "solid-js";
import { Counter } from "./Counter";
import styles from "./App.module.css";

const Chart = lazy(() => import("./Chart"));

export default function App() {
  const [items] = createSignal(["one", "two"]);
  return (
    <main class={styles.page}>
      <h1>Solid</h1>
      <Counter />
      <ul>
        <For each={items()}>{(item) => <li>{item}</li>}</For>
      </ul>
      <Show when={items().length > 1}>
        <p>There are many.</p>
      </Show>
      <Loading fallback={<p>Loading</p>}>
        <Chart />
      </Loading>
    </main>
  );
}
