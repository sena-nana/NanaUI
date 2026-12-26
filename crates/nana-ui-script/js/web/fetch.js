// `fetch` over the host's `FetchHost`. A response comes whole: there are no
// streams, and `fetch` resolves when the body is there.
import { AbortSignal } from "./abort.js";
import { decode, encode } from "./encoding.js";
import { URL, URLSearchParams } from "./url.js";
import { ask } from "../outbox.js";
import { FETCH } from "../protocol.js";

const byteString = (value) => {
  const text = `${value}`;
  if (/[^\0-\xff]/.test(text)) throw new TypeError(`Headers: "${text}" has characters beyond Latin-1`);
  return text;
};
const named = (value) => {
  const name = byteString(value).toLowerCase();
  if (!/^[!#$%&'*+\-.^_`|~\da-z]+$/.test(name)) throw new TypeError(`Headers: invalid name "${value}"`);
  return name;
};
const valued = (value) => {
  const text = byteString(value).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
  if (/[\0\n\r]/.test(text)) throw new TypeError("Headers: invalid value");
  return text;
};

export class Headers {
  #map = new Map();

  constructor(init) {
    if (init === undefined || init === null) return;
    if (typeof init !== "object") throw new TypeError("Headers: the init is not an object");
    for (const pair of init[Symbol.iterator] ? init : Object.entries(init)) {
      const [name, value, ...more] = pair;
      if (pair.length < 2 || more.length) throw new TypeError("Headers: a pair needs a name and a value");
      this.append(name, value);
    }
  }
  get [Symbol.toStringTag]() {
    return "Headers";
  }
  append(name, value) {
    name = named(name);
    const values = this.#map.get(name);
    if (values) values.push(valued(value));
    else this.#map.set(name, [valued(value)]);
  }
  delete(name) {
    this.#map.delete(named(name));
  }
  get(name) {
    return this.#map.get(named(name))?.join(", ") ?? null;
  }
  getSetCookie() {
    return [...(this.#map.get("set-cookie") ?? [])];
  }
  has(name) {
    return this.#map.has(named(name));
  }
  set(name, value) {
    this.#map.set(named(name), [valued(value)]);
  }
  forEach(run, self) {
    for (const [name, value] of this) run.call(self, value, name, this);
  }
  *entries() {
    for (const name of [...this.#map.keys()].sort()) {
      const values = this.#map.get(name);
      if (name === "set-cookie") for (const value of values) yield [name, value];
      else yield [name, values.join(", ")];
    }
  }
  *keys() {
    for (const [name] of this.entries()) yield name;
  }
  *values() {
    for (const [, value] of this.entries()) yield value;
  }
  [Symbol.iterator]() {
    return this.entries();
  }
}

// ---- Bodies ----

/** What a body is sent as, and its type unless the headers say one. */
function bodyOf(init) {
  if (init instanceof ArrayBuffer) return [new Uint8Array(init.slice())];
  if (ArrayBuffer.isView(init)) return [new Uint8Array(init.buffer, init.byteOffset, init.byteLength).slice()];
  if (init instanceof URLSearchParams) return [`${init}`, "application/x-www-form-urlencoded;charset=UTF-8"];
  return [`${init}`.toWellFormed(), "text/plain;charset=UTF-8"];
}

let contentOf;
let take;

class Body {
  // Text, bytes, or `null` for none.
  #content;
  #used = false;
  #headers;

  static {
    contentOf = (body) => body.#content;
    /** The content, which can be had once. */
    take = (body) => {
      if (body.#used) throw new TypeError("The body was already read");
      body.#used = body.#content !== null;
      return body.#content ?? "";
    };
  }
  constructor(content, type, headers) {
    this.#content = content;
    this.#headers = headers;
    if (type && !headers.has("content-type")) headers.set("content-type", type);
  }
  get headers() {
    return this.#headers;
  }
  get bodyUsed() {
    return this.#used;
  }
  async text() {
    const content = take(this);
    const text = typeof content === "string" ? content : decode(content);
    return text.startsWith("\ufeff") ? text.slice(1) : text;
  }
  async json() {
    return JSON.parse(await this.text());
  }
  async bytes() {
    const content = take(this);
    return typeof content === "string" ? encode(content) : content;
  }
  async arrayBuffer() {
    return (await this.bytes()).buffer;
  }
}

/** The content of `body` for a copy of it. */
const copied = (body) => {
  if (body.bodyUsed) throw new TypeError("The body was already read");
  const content = contentOf(body);
  return typeof content === "string" ? content : (content?.slice() ?? null);
};

const METHODS = /^(delete|get|head|options|post|put)$/i;

export class Request extends Body {
  #url;
  #method;
  #signal;

  constructor(input, init = {}) {
    const from = input instanceof Request ? input : null;
    const url = new URL(from ? from.url : input);
    if (url.username || url.password) throw new TypeError("Request: the URL has credentials");
    let method = `${init.method ?? from?.method ?? "GET"}`;
    if (METHODS.test(method)) method = method.toUpperCase();
    if (!/^[!#$%&'*+\-.^_`|~\da-z]+$/i.test(method) || /^(connect|trace|track)$/i.test(method)) {
      throw new TypeError(`Request: the method ${method} is not allowed`);
    }
    if ((init.redirect ?? "follow") !== "follow") throw new TypeError('Request: only redirect: "follow" is supported');
    const [content = null, type] = (init.body ?? null) !== null ? bodyOf(init.body) : [from && copied(from)];
    if (content !== null && /^(GET|HEAD)$/.test(method)) throw new TypeError(`Request: ${method} has no body`);
    super(content, type, new Headers(init.headers ?? from?.headers));
    // The body went to this one.
    if (from && (init.body ?? null) === null) take(from);
    this.#url = url.href;
    this.#method = method;
    this.#signal = (init.signal === undefined ? from?.signal : init.signal) ?? new AbortSignal();
  }
  get [Symbol.toStringTag]() {
    return "Request";
  }
  get url() {
    return this.#url;
  }
  get method() {
    return this.#method;
  }
  get signal() {
    return this.#signal;
  }
  clone() {
    const { method, headers, signal } = this;
    return new Request(this.#url, { method, headers, signal, body: copied(this) });
  }
}

/** The init of a response a host gave: any status, and no type of ours. */
class Received {
  constructor(from) {
    Object.assign(this, from);
  }
}

export class Response extends Body {
  #init;

  constructor(body = null, init = {}) {
    const { status = 200, statusText = "", headers, url = "", redirected = false } = init;
    const none = /^(204|205|304)$/.test(status);
    if (init instanceof Received) super(none ? null : body, null, new Headers(headers));
    else {
      if (!(status >= 200 && status <= 599)) throw new RangeError(`Response: invalid status ${status}`);
      if (none && body !== null) throw new TypeError(`Response: ${status} has no body`);
      const [content, type] = body === null ? [null] : bodyOf(body);
      super(content, type, new Headers(headers));
    }
    this.#init = { status: Math.trunc(status), statusText: `${statusText}`, url, redirected };
  }
  static json(data, init) {
    const response = new Response(JSON.stringify(data), init);
    if (!new Headers(init?.headers).has("content-type")) response.headers.set("content-type", "application/json");
    return response;
  }
  get [Symbol.toStringTag]() {
    return "Response";
  }
  get type() {
    return this.#init.url ? "basic" : "default";
  }
  get url() {
    return this.#init.url;
  }
  get redirected() {
    return this.#init.redirected;
  }
  get status() {
    return this.#init.status;
  }
  get ok() {
    return this.status >= 200 && this.status <= 299;
  }
  get statusText() {
    return this.#init.statusText;
  }
  clone() {
    return new Response(copied(this), new Received({ ...this.#init, headers: this.headers }));
  }
}

// ---- fetch ----

// The connection's, which are the host's to write.
const HOSTS = /^(connection|content-length|expect|host|keep-alive|te|trailer|transfer-encoding|upgrade)$/;

export async function fetch(input, init) {
  // Here, so that its stack names the caller.
  const failure = new TypeError("");
  const request = new Request(input, init);
  const { url, method, signal } = request;
  signal.throwIfAborted();
  const headers = [...request.headers].filter(([name]) => !HOSTS.test(name)).flat();
  const sent = { url, method, headers, body: take(request) };
  const [head, body] = await ask(FETCH, sent, null, failure, signal);
  return new Response(body, new Received({ ...head, url: head.url.replace(/#.*/, "") }));
}
