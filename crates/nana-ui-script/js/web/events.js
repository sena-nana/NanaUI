// Events without a tree: a target calls its own listeners.

export class Event {
  #type;
  #cancelable;
  #prevented = false;
  #stopped = false;
  target = null;
  currentTarget = null;
  timeStamp = performance.now();

  constructor(type, { cancelable = false } = {}) {
    this.#type = String(type);
    this.#cancelable = Boolean(cancelable);
  }
  get [Symbol.toStringTag]() {
    return "Event";
  }
  get type() {
    return this.#type;
  }
  get bubbles() {
    return false;
  }
  get cancelable() {
    return this.#cancelable;
  }
  get defaultPrevented() {
    return this.#prevented;
  }
  preventDefault() {
    if (this.#cancelable) this.#prevented = true;
  }
  stopPropagation() {}
  stopImmediatePropagation() {
    this.#stopped = true;
  }
  static stopped(event) {
    return event.#stopped;
  }
}

export class EventTarget {
  #listeners = [];

  get [Symbol.toStringTag]() {
    return "EventTarget";
  }
  addEventListener(type, listener, options) {
    const { capture = false, once = false, signal } = typeof options === "object" && options ? options : { capture: options };
    if (!listener || signal?.aborted) return;
    const has = (one) => one.type === type && one.listener === listener && one.capture === Boolean(capture);
    if (this.#listeners.some(has)) return;
    this.#listeners.push({ type, listener, capture: Boolean(capture), once });
    signal?.addEventListener("abort", () => this.removeEventListener(type, listener, { capture }), { once: true });
  }
  removeEventListener(type, listener, options) {
    const capture = Boolean(typeof options === "object" ? options?.capture : options);
    this.#listeners = this.#listeners.filter(
      (one) => one.type !== type || one.listener !== listener || one.capture !== capture,
    );
  }
  dispatchEvent(event) {
    event.target = event.currentTarget = this;
    for (const one of this.#listeners.filter(({ type }) => type === event.type)) {
      // One that an earlier listener removed is not called.
      if (!this.#listeners.includes(one)) continue;
      if (one.once) this.removeEventListener(one.type, one.listener, one);
      try {
        if (typeof one.listener === "function") one.listener.call(this, event);
        else one.listener.handleEvent(event);
      } catch (error) {
        console.error(error);
      }
      if (Event.stopped(event)) break;
    }
    event.currentTarget = null;
    return !event.defaultPrevented;
  }
}
