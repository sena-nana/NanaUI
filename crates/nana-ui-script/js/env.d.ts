// The globals a NanaUI script has besides the language's own. There is no
// `document` or `window`; leave `DOM` out of tsconfig's `lib`.
import "@vue/runtime-core";

declare module "@vue/runtime-core" {
  interface App {
    /** Show the application where the Rust host mounts the script's view. */
    mount(): void;
  }
}

declare global {
  function setTimeout<A extends unknown[]>(run: (...args: A) => void, ms?: number, ...args: A): number;
  function setInterval<A extends unknown[]>(run: (...args: A) => void, ms?: number, ...args: A): number;
  function clearTimeout(id: number | undefined): void;
  function clearInterval(id: number | undefined): void;
  const console: Record<"debug" | "log" | "info" | "warn" | "error", (...args: unknown[]) => void>;
}
