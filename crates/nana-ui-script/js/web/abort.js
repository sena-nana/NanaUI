import { Event, EventTarget } from "./events.js";

let abort;

export class AbortSignal extends EventTarget {
  #aborted = false;
  #reason;
  onabort = null;

  static {
    abort = (signal, reason = new DOMException("The operation was aborted", "AbortError")) => {
      if (signal.#aborted) return;
      signal.#aborted = true;
      signal.#reason = reason;
      const event = new Event("abort");
      signal.dispatchEvent(event);
    };
  }
  constructor() {
    super();
    this.addEventListener("abort", (event) => this.onabort?.(event));
  }
  get [Symbol.toStringTag]() {
    return "AbortSignal";
  }
  get aborted() {
    return this.#aborted;
  }
  get reason() {
    return this.#reason;
  }
  throwIfAborted() {
    if (this.#aborted) throw this.#reason;
  }
  static abort(reason) {
    const signal = new AbortSignal();
    abort(signal, reason);
    return signal;
  }
  static timeout(ms) {
    const signal = new AbortSignal();
    setTimeout(() => abort(signal, new DOMException("The operation timed out", "TimeoutError")), ms);
    return signal;
  }
  static any(signals) {
    const signal = new AbortSignal();
    const sources = [...signals];
    const done = sources.find((source) => source.aborted);
    if (done) abort(signal, done.reason);
    else {
      for (const source of sources) {
        source.addEventListener("abort", () => abort(signal, source.reason), { once: true, signal });
      }
    }
    return signal;
  }
}

export class AbortController {
  #signal = new AbortSignal();

  get [Symbol.toStringTag]() {
    return "AbortController";
  }
  get signal() {
    return this.#signal;
  }
  abort(reason) {
    abort(this.#signal, reason);
  }
}
