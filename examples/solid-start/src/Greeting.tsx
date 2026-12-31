import { createMemo, createSignal } from "solid-js";
import { greet } from "./greet";

export function Greeting() {
  const [name, setName] = createSignal("Solid");
  const greeting = createMemo(() => greet(name()));
  return (
    <p>
      <span id="greeting">{greeting()}</span>
      <button id="rename" onClick={() => setName("browser")}>
        Ask again
      </button>
    </p>
  );
}
