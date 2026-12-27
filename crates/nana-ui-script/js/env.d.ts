// The globals a NanaUI script has besides the language's own. There is no
// `document` or `window`; leave `DOM` out of tsconfig's `lib`.
import "@vue/runtime-core";

declare module "@vue/runtime-core" {
  interface App {
    /** Show the application where the Rust host mounts the script's view. */
    mount(): void;
  }
  interface GlobalComponents {
    /** With the name of a registered component. */
    component: new () => { $props: { is: string } & Record<string, unknown> };
    /** Shows `#fallback` in place of a content that failed. */
    ErrorBoundary: new () => {
      $props: { key?: PropertyKey };
      $slots: {
        default?: () => unknown;
        fallback?: (props: { errors: Error[]; reset: () => void }) => unknown;
      };
    };
  }
}

declare global {
  function setTimeout<A extends unknown[]>(run: (...args: A) => void, ms?: number, ...args: A): number;
  function setInterval<A extends unknown[]>(run: (...args: A) => void, ms?: number, ...args: A): number;
  function clearTimeout(id: number | undefined): void;
  function clearInterval(id: number | undefined): void;
  function queueMicrotask(run: () => void): void;
  function structuredClone<T>(value: T, options?: { transfer?: ArrayBuffer[] }): T;
  function atob(data: string): string;
  function btoa(data: string): string;
  const console: Record<"debug" | "log" | "info" | "warn" | "error", (...args: unknown[]) => void>;
  const performance: { now(): number };

  /** Asks the Rust host, which allows it origin by origin. Bodies come and go
   * whole: there are no streams, `Blob` or `FormData`. */
  function fetch(input: string | URL | Request, init?: RequestInit): Promise<Response>;
  type BodyInit = string | ArrayBuffer | ArrayBufferView | URLSearchParams;
  type HeadersInit = Headers | Record<string, string> | Iterable<[string, string]>;
  interface RequestInit {
    method?: string;
    headers?: HeadersInit;
    body?: BodyInit | null;
    signal?: AbortSignal | null;
    redirect?: "follow";
  }
  interface ResponseInit {
    status?: number;
    statusText?: string;
    headers?: HeadersInit;
  }
  class Headers {
    constructor(init?: HeadersInit);
    append(name: string, value: string): void;
    delete(name: string): void;
    get(name: string): string | null;
    getSetCookie(): string[];
    has(name: string): boolean;
    set(name: string, value: string): void;
    forEach(run: (value: string, name: string, headers: Headers) => void, self?: unknown): void;
    entries(): IterableIterator<[string, string]>;
    keys(): IterableIterator<string>;
    values(): IterableIterator<string>;
    [Symbol.iterator](): IterableIterator<[string, string]>;
  }
  interface Body {
    readonly headers: Headers;
    readonly bodyUsed: boolean;
    text(): Promise<string>;
    json(): Promise<any>;
    bytes(): Promise<Uint8Array<ArrayBuffer>>;
    arrayBuffer(): Promise<ArrayBuffer>;
  }
  interface Request extends Body {}
  class Request {
    constructor(input: string | URL | Request, init?: RequestInit);
    readonly url: string;
    readonly method: string;
    readonly signal: AbortSignal;
    clone(): Request;
  }
  interface Response extends Body {}
  class Response {
    constructor(body?: BodyInit | null, init?: ResponseInit);
    static json(data: unknown, init?: ResponseInit): Response;
    readonly type: "basic" | "default";
    readonly url: string;
    readonly redirected: boolean;
    readonly status: number;
    readonly ok: boolean;
    readonly statusText: string;
    clone(): Response;
  }

  class Event {
    constructor(type: string, options?: { cancelable?: boolean });
    readonly type: string;
    readonly target: EventTarget | null;
    readonly currentTarget: EventTarget | null;
    readonly timeStamp: number;
    readonly bubbles: boolean;
    readonly cancelable: boolean;
    readonly defaultPrevented: boolean;
    preventDefault(): void;
    stopPropagation(): void;
    stopImmediatePropagation(): void;
  }
  type EventListener = ((event: Event) => void) | { handleEvent(event: Event): void };
  class EventTarget {
    addEventListener(
      type: string,
      listener: EventListener | null,
      options?: boolean | { capture?: boolean; once?: boolean; signal?: AbortSignal },
    ): void;
    removeEventListener(type: string, listener: EventListener | null, options?: boolean | { capture?: boolean }): void;
    dispatchEvent(event: Event): boolean;
  }
  class AbortSignal extends EventTarget {
    private constructor();
    static abort(reason?: unknown): AbortSignal;
    static timeout(ms: number): AbortSignal;
    static any(signals: Iterable<AbortSignal>): AbortSignal;
    readonly aborted: boolean;
    readonly reason: any;
    onabort: ((event: Event) => void) | null;
    throwIfAborted(): void;
  }
  class AbortController {
    readonly signal: AbortSignal;
    abort(reason?: unknown): void;
  }
  class DOMException extends Error {
    constructor(message?: string, name?: string);
    readonly code: number;
  }

  class URL {
    constructor(url: string | URL, base?: string | URL);
    static canParse(url: string | URL, base?: string | URL): boolean;
    static parse(url: string | URL, base?: string | URL): URL | null;
    href: string;
    readonly origin: string;
    protocol: string;
    username: string;
    password: string;
    host: string;
    hostname: string;
    port: string;
    pathname: string;
    search: string;
    readonly searchParams: URLSearchParams;
    hash: string;
    toJSON(): string;
  }
  class URLSearchParams {
    constructor(init?: string | Record<string, string> | Iterable<[string, string]> | URLSearchParams);
    readonly size: number;
    append(name: string, value: string): void;
    delete(name: string, value?: string): void;
    get(name: string): string | null;
    getAll(name: string): string[];
    has(name: string, value?: string): boolean;
    set(name: string, value: string): void;
    sort(): void;
    forEach(run: (value: string, name: string, params: URLSearchParams) => void, self?: unknown): void;
    entries(): IterableIterator<[string, string]>;
    keys(): IterableIterator<string>;
    values(): IterableIterator<string>;
    [Symbol.iterator](): IterableIterator<[string, string]>;
  }
  class TextEncoder {
    readonly encoding: "utf-8";
    encode(text?: string): Uint8Array<ArrayBuffer>;
    encodeInto(text: string, target: Uint8Array): { read: number; written: number };
  }
  class TextDecoder {
    constructor(label?: string, options?: { fatal?: boolean; ignoreBOM?: boolean });
    readonly encoding: "utf-8";
    readonly fatal: boolean;
    readonly ignoreBOM: boolean;
    decode(data?: ArrayBuffer | ArrayBufferView, options?: { stream?: boolean }): string;
  }
}
