// URLs as https://url.spec.whatwg.org parses them, each part at once
// instead of a character at a time. International domain names are mapped
// with NFKC and lower case, which is what UTS 46 does to all but rare ones;
// its tables would be ten times this file.
import { decodeBinary } from "./encoding.js";

const PORTS = { "http:": 80, "https:": 443, "ws:": 80, "wss:": 443, "ftp:": 21, "file:": null };
const special = (url) => Object.hasOwn(PORTS, url.scheme);

// What each part writes as `%XX`.
const CONTROL = /[^\x20-\x7e]/gu;
const FRAGMENT = /[^\x21\x23-\x3b\x3d\x3f-\x5f\x61-\x7e]/gu;
const QUERY = /[^\x21\x24-\x3b\x3d\x3f-\x7e]/gu;
const SPECIAL_QUERY = /[^\x21\x24-\x26\x28-\x3b\x3d\x3f-\x7e]/gu;
const PATH = /[^\x21\x24-\x3b\x3d\x40-\x5d\x5f\x61-\x7a\x7c\x7e]/gu;
const USER = /[^\x21\x24-\x2e\x30-\x39\x41-\x5a\x5f\x61-\x7a\x7e]/gu;
const percent = (text, set) =>
  text
    .toWellFormed()
    .replace(set, (c) => (c < "\x80" ? `%${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, "0")}` : encodeURIComponent(c)));

class Invalid extends Error {}
const invalid = () => {
  throw new Invalid();
};

// ---- Hosts ----

const FORBIDDEN = /[\0\t\n\r #/:<>?@[\\\]^|]/;
const FORBIDDEN_DOMAIN = /[\0-\x20#%/:<>?@[\\\]^|\x7f]/;

function ipv4Number(part) {
  if (part === "") return NaN;
  const [, hex, octal] = /^(?:0x([\da-f]*)|0(\d+))$/i.exec(part) ?? [];
  if (hex !== undefined) return hex ? parseInt(hex, 16) : 0;
  if (octal !== undefined) return /^[0-7]+$/.test(octal) ? parseInt(octal, 8) : NaN;
  return /^\d+$/.test(part) ? Number(part) : NaN;
}

/** An address when `host` ends in a number, else nothing. */
function ipv4(host) {
  const parts = host.split(".");
  if (parts.at(-1) === "" && parts.length > 1) parts.pop();
  if (!/^\d+$/.test(parts.at(-1)) && Number.isNaN(ipv4Number(parts.at(-1)))) return undefined;
  const numbers = parts.map(ipv4Number);
  const last = numbers.pop();
  if (parts.length > 4 || !(last < 256 ** (4 - numbers.length)) || numbers.some((n) => !(n < 256))) invalid();
  const address = numbers.reduce((sum, n, at) => sum + n * 256 ** (3 - at), last);
  return [24, 16, 8, 0].map((bits) => Math.floor(address / 2 ** bits) % 256).join(".");
}

function ipv6(text) {
  const halves = text.split("::");
  if (halves.length > 2) invalid();
  const read = (half, end) => {
    if (half === "") return [];
    const parts = half.split(":");
    return parts.flatMap((part, at) => {
      if (end && at === parts.length - 1 && part.includes(".")) {
        const bytes = part.split(".");
        if (bytes.length !== 4 || bytes.some((n) => !/^(0|[1-9]\d{0,2})$/.test(n) || n > 255)) invalid();
        return [bytes[0] * 256 + +bytes[1], bytes[2] * 256 + +bytes[3]];
      }
      return /^[\da-f]{1,4}$/i.test(part) ? [parseInt(part, 16)] : invalid();
    });
  };
  const head = read(halves[0], halves.length === 1);
  const tail = halves.length === 2 ? read(halves[1], true) : [];
  const gap = 8 - head.length - tail.length;
  if (halves.length === 2 ? gap < 1 : gap !== 0) invalid();
  const pieces = [...head, ...new Array(gap).fill(0), ...tail];
  // The first of the longest runs of zeros is left out.
  let [start, length] = [-1, 1];
  for (let at = 0; at < 8; at++) {
    let end = at;
    while (pieces[end] === 0) end++;
    if (end - at > length) [start, length] = [at, end - at];
    at = Math.max(at, end);
  }
  const hex = (list) => list.map((n) => n.toString(16)).join(":");
  return start < 0 ? hex(pieces) : `${hex(pieces.slice(0, start))}::${hex(pieces.slice(start + length))}`;
}

const DIGITS = "abcdefghijklmnopqrstuvwxyz0123456789";

/** https://www.rfc-editor.org/rfc/rfc3492: a label with other than ASCII. */
function punycode(label) {
  const points = [...label].map((c) => c.codePointAt(0));
  const basic = points.filter((point) => point < 128);
  let out = basic.length ? `${String.fromCharCode(...basic)}-` : "";
  let [n, delta, bias, done] = [128, 0, 72, basic.length];
  while (done < points.length) {
    const next = Math.min(...points.filter((point) => point >= n));
    delta += (next - n) * (done + 1);
    n = next;
    for (const point of points) {
      if (point < n) delta++;
      if (point !== n) continue;
      let q = delta;
      for (let k = 36; ; k += 36) {
        const t = Math.min(26, Math.max(1, k - bias));
        if (q < t) break;
        out += DIGITS[t + ((q - t) % (36 - t))];
        q = Math.floor((q - t) / (36 - t));
      }
      out += DIGITS[q];
      delta = Math.floor(delta / (done === basic.length ? 700 : 2));
      delta += Math.floor(delta / (done + 1));
      let k = 0;
      for (; delta > 455; k += 36) delta = Math.floor(delta / 35);
      bias = k + Math.floor((36 * delta) / (delta + 38));
      delta = 0;
      done++;
    }
    delta++;
    n++;
  }
  return `xn--${out}`;
}
function domain(text) {
  try {
    text = decodeURIComponent(text);
  } catch {
    invalid();
  }
  if (/[^\0-\x7f]/.test(text)) {
    text = text
      .replace(/[\xad\u200b\u2060\ufeff\u180b-\u180d\ufe00-\ufe0f]/g, "")
      .normalize("NFKC")
      .toLowerCase()
      .normalize("NFKC")
      .replaceAll("\u3002", ".");
    if (/[\p{C}\p{Z}\ufffd]/u.test(text)) invalid();
    text = text.split(".").map((label) => (/[^\0-\x7f]/.test(label) ? punycode(label) : label)).join(".");
  }
  text = text.toLowerCase();
  if (text === "" || FORBIDDEN_DOMAIN.test(text)) invalid();
  return ipv4(text) ?? text;
}

function hostOf(text, isSpecial) {
  if (text.startsWith("[")) return text.endsWith("]") ? `[${ipv6(text.slice(1, -1))}]` : invalid();
  if (isSpecial) return domain(text);
  return FORBIDDEN.test(text) ? invalid() : percent(text, CONTROL);
}

// ---- Parts ----

const clean = (text) => text.replace(/[\t\n\r]/g, "");
const DRIVE = /^[a-z][:|]$/i;
const startsWithDrive = (text) => /^[a-z][:|](?:[/\\?#]|$)/i.test(text);

function shorten(url) {
  if (url.scheme === "file:" && url.path.length === 1 && /^[a-z]:$/i.test(url.path[0])) return;
  url.path.pop();
}

/** The path `text`, its first slash included, after what `url` has. */
function readPath(url, text) {
  const slashes = special(url) ? /[/\\]/ : /\//;
  if (slashes.test(text[0] ?? "")) text = text.slice(1);
  else if (text === "" && !special(url)) return;
  const parts = text.split(slashes);
  for (const [at, part] of parts.entries()) {
    const last = at === parts.length - 1;
    if (/^(\.|%2e){2}$/i.test(part)) {
      shorten(url);
      if (last) url.path.push("");
    } else if (/^(\.|%2e)$/i.test(part)) {
      if (last) url.path.push("");
    } else if (url.scheme === "file:" && url.path.length === 0 && DRIVE.test(part)) {
      url.path.push(`${part[0]}:`);
    } else {
      url.path.push(percent(part, PATH));
    }
  }
}

const readQuery = (url, text) => percent(text, special(url) ? SPECIAL_QUERY : QUERY);

/** `?query#fragment`, or nothing. */
function readTail(url, text) {
  const hash = text.indexOf("#");
  if (hash >= 0) {
    url.fragment = percent(text.slice(hash + 1), FRAGMENT);
    text = text.slice(0, hash);
  }
  if (text) url.query = readQuery(url, text.slice(1));
}

function readPathAndTail(url, text) {
  const end = text.search(/[?#]/);
  readPath(url, end < 0 ? text : text.slice(0, end));
  if (end >= 0) readTail(url, text.slice(end));
}

function readPort(url, digits) {
  if (digits === "") return;
  if (!(digits <= 65535)) invalid();
  url.port = Number(digits) === PORTS[url.scheme] ? null : Number(digits);
}

/** `host` or `host:port`; the port, `undefined` without a `:`. */
function readHost(url, text) {
  const [host] = /^(?:\[[^\]]*\]|[^:])*/.exec(text);
  if (host === "" && (special(url) || text !== "")) invalid();
  url.host = host === "" ? "" : hostOf(host, special(url));
  return host === text ? undefined : text.slice(host.length + 1);
}

/** What follows `scheme://`. */
function readAuthority(url, text) {
  const end = text.search(special(url) ? /[/\\?#]/ : /[/?#]/);
  let authority = end < 0 ? text : text.slice(0, end);
  const at = authority.lastIndexOf("@");
  if (at >= 0) {
    const [, user, , password = ""] = /^([^:]*)(:(.*))?$/s.exec(authority.slice(0, at));
    url.username = percent(user, USER);
    url.password = percent(password, USER);
    authority = authority.slice(at + 1);
    if (authority === "") invalid();
  }
  const port = readHost(url, authority) ?? "";
  if (!/^\d*$/.test(port)) invalid();
  readPort(url, port);
  readPathAndTail(url, end < 0 ? "" : text.slice(end));
}

const inherit = (url, base, ...parts) => {
  for (const part of parts) url[part] = part === "path" ? [...base.path] : base[part];
};

function readRelative(url, base, text) {
  url.scheme = base.scheme;
  const slashes = special(url) ? /^[/\\]{2,}/ : /^\/\//;
  if (slashes.test(text)) return readAuthority(url, text.replace(slashes, ""));
  inherit(url, base, "username", "password", "host", "port");
  if ((special(url) ? /^[/\\]/ : /^\//).test(text)) return readPathAndTail(url, text);
  inherit(url, base, "path", "query");
  return readTailOrRest(url, text);
}

/** After a base's path and query: only a tail, or a path beside the base's. */
function readTailOrRest(url, text) {
  if (text === "") return;
  if (text[0] === "?" || text[0] === "#") return readTail(url, text);
  url.query = null;
  shorten(url);
  readBeside(url, text);
}

/** A path without its slash: `readPath` would take a first one away. */
const readBeside = (url, text) => readPathAndTail(url, `/${text}`);

function readFile(url, base, text) {
  url.scheme = "file:";
  url.host = "";
  const from = base?.scheme === "file:" ? base : null;
  if (/^[/\\]{2}/.test(text)) {
    text = text.slice(2);
    const end = text.search(/[/\\?#]/);
    const host = end < 0 ? text : text.slice(0, end);
    if (DRIVE.test(host)) return readBeside(url, text);
    if (host) url.host = hostOf(host, true);
    if (url.host === "localhost") url.host = "";
    return readPathAndTail(url, end < 0 ? "" : text.slice(end));
  }
  if (/^[/\\]/.test(text)) {
    if (from) {
      url.host = from.host;
      if (!startsWithDrive(text.slice(1)) && /^[a-z]:$/i.test(from.path[0] ?? "")) url.path.push(from.path[0]);
    }
    return readPathAndTail(url, text);
  }
  if (!from) return text === "" || /^[?#]/.test(text) ? readPathAndTail(url, text) : readBeside(url, text);
  inherit(url, from, "host", "path", "query");
  if (!startsWithDrive(text)) return readTailOrRest(url, text);
  url.path = [];
  url.query = null;
  return readBeside(url, text);
}

function parse(input, base) {
  const text = clean(input.replace(/^[\0-\x20]+|[\0-\x20]+$/g, ""));
  const url = { scheme: "", username: "", password: "", host: null, port: null, path: [], query: null, fragment: null };
  const [scheme] = /^[a-z][a-z\d+.-]*:/i.exec(text) ?? [];
  if (!scheme) {
    if (!base) invalid();
    if (typeof base.path === "string") {
      if (text[0] !== "#") invalid();
      Object.assign(url, base, { fragment: null });
      readTail(url, text);
    } else if (base.scheme === "file:") readFile(url, base, text);
    else readRelative(url, base, text);
    return url;
  }
  const rest = text.slice(scheme.length);
  url.scheme = scheme.toLowerCase();
  if (url.scheme === "file:") readFile(url, base, rest);
  else if (special(url)) {
    if (base?.scheme === url.scheme && !/^\/\//.test(rest)) readRelative(url, base, rest);
    else readAuthority(url, rest.replace(/^[/\\]+/, ""));
  } else if (rest.startsWith("//")) readAuthority(url, rest.slice(2));
  else if (rest.startsWith("/")) readPathAndTail(url, rest);
  else {
    const end = rest.search(/[?#]/);
    // A space before a tail would be lost when that is removed.
    url.path = percent(end < 0 ? rest : rest.slice(0, end).replace(/ $/, "%20"), CONTROL);
    if (end >= 0) readTail(url, rest.slice(end));
  }
  return url;
}

const pathText = ({ path }) => (typeof path === "string" ? path : path.map((part) => `/${part}`).join(""));
const hostText = ({ host, port }) => (host === null ? "" : port === null ? host : `${host}:${port}`);

function text(url) {
  let authority = "";
  if (url.host !== null) {
    const user = url.username || url.password ? `${url.username}${url.password && `:${url.password}`}@` : "";
    authority = `//${user}${hostText(url)}`;
  } else if (typeof url.path !== "string" && url.path.length > 1 && url.path[0] === "") {
    // Or the path would read as a host.
    authority = "/.";
  }
  const query = url.query === null ? "" : `?${url.query}`;
  return `${url.scheme}${authority}${pathText(url)}${query}${url.fragment === null ? "" : `#${url.fragment}`}`;
}

// ---- URLSearchParams ----

const unform = (part) => {
  part = part.replaceAll("+", " ");
  if (!part.includes("%")) return part;
  const binary = unescape(encodeURIComponent(part));
  return decodeBinary(binary.replace(/%([\da-f]{2})/gi, (_, hex) => String.fromCharCode(parseInt(hex, 16))));
};
const form = (part) =>
  encodeURIComponent(part.toWellFormed()).replace(/%20|[!'()~]/g, (c) =>
    c === "%20" ? "+" : `%${c.charCodeAt(0).toString(16).toUpperCase()}`,
  );

let follow;
let refill;

export class URLSearchParams {
  #list = [];
  #changed = () => {};

  static {
    follow = (params, changed) => void (params.#changed = changed);
    refill = (params, query) => {
      params.#list = [];
      for (const pair of query.split("&")) {
        if (!pair) continue;
        const [, name, , value = ""] = /^([^=]*)(=(.*))?$/s.exec(pair);
        params.#list.push([unform(name), unform(value)]);
      }
    };
  }
  constructor(init = "") {
    if (typeof init === "object" && init !== null) {
      const pairs = init[Symbol.iterator] ? [...init].map((pair) => [...pair]) : Object.entries(init);
      if (pairs.some((pair) => pair.length !== 2)) throw new TypeError("URLSearchParams: a pair needs a name and a value");
      this.#list = pairs.map(([name, value]) => [`${name}`.toWellFormed(), `${value}`.toWellFormed()]);
    } else refill(this, `${init}`.toWellFormed().replace(/^\?/, ""));
  }
  get [Symbol.toStringTag]() {
    return "URLSearchParams";
  }
  get size() {
    return this.#list.length;
  }
  append(name, value) {
    this.#list.push([`${name}`.toWellFormed(), `${value}`.toWellFormed()]);
    this.#changed();
  }
  delete(name, value) {
    this.#list = this.#list.filter((pair) => pair[0] !== `${name}` || (value !== undefined && pair[1] !== `${value}`));
    this.#changed();
  }
  get(name) {
    return this.#list.find((pair) => pair[0] === `${name}`)?.[1] ?? null;
  }
  getAll(name) {
    return this.#list.filter((pair) => pair[0] === `${name}`).map((pair) => pair[1]);
  }
  has(name, value) {
    return this.#list.some((pair) => pair[0] === `${name}` && (value === undefined || pair[1] === `${value}`));
  }
  set(name, value) {
    const first = this.#list.find((pair) => pair[0] === `${name}`);
    if (!first) return this.append(name, value);
    first[1] = `${value}`.toWellFormed();
    this.#list = this.#list.filter((pair) => pair === first || pair[0] !== `${name}`);
    this.#changed();
  }
  sort() {
    this.#list.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    this.#changed();
  }
  forEach(run, self) {
    for (const [name, value] of this) run.call(self, value, name, this);
  }
  *entries() {
    for (let at = 0; at < this.#list.length; at++) yield [...this.#list[at]];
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
  toString() {
    return this.#list.map(([name, value]) => `${form(name)}=${form(value)}`).join("&");
  }
}

// ---- URL ----

const attempt = (run) => {
  try {
    return run();
  } catch (error) {
    if (error instanceof Invalid) return null;
    throw error;
  }
};
const parsed = (input, base) => attempt(() => parse(`${input}`, base === undefined ? undefined : parse(`${base}`)));

export class URL {
  #url;
  #params = null;

  constructor(input, base) {
    this.#url = parsed(input, base);
    if (!this.#url) throw new TypeError(`Invalid URL: ${input}`);
  }
  static canParse(input, base) {
    return parsed(input, base) !== null;
  }
  static parse(input, base) {
    return URL.canParse(input, base) ? new URL(input, base) : null;
  }
  /** Change parts; what is invalid changes nothing. */
  #set(change) {
    const next = { ...this.#url };
    if (typeof next.path !== "string") next.path = [...next.path];
    if (attempt(() => change(next) ?? true)) this.#url = next;
  }
  get [Symbol.toStringTag]() {
    return "URL";
  }
  get href() {
    return text(this.#url);
  }
  set href(value) {
    const url = parsed(value);
    if (!url) throw new TypeError(`Invalid URL: ${value}`);
    this.#url = url;
    this.#refill();
  }
  get origin() {
    const { scheme } = this.#url;
    if (scheme === "blob:") {
      const inner = parsed(pathText(this.#url));
      return /^https?:$/.test(inner?.scheme) ? `${inner.scheme}//${hostText(inner)}` : "null";
    }
    return special(this.#url) && scheme !== "file:" ? `${scheme}//${hostText(this.#url)}` : "null";
  }
  get protocol() {
    return this.#url.scheme;
  }
  set protocol(value) {
    const [scheme] = /^[a-z][a-z\d+.-]*:/i.exec(clean(`${value}:`)) ?? [];
    if (!scheme) return;
    this.#set((url) => {
      const next = { ...url, scheme: scheme.toLowerCase() };
      if (special(next) !== special(url)) invalid();
      if (next.scheme === "file:" && (url.username || url.password || url.port !== null)) invalid();
      if (url.scheme === "file:" && !url.host) invalid();
      url.scheme = next.scheme;
      if (url.port === PORTS[url.scheme]) url.port = null;
    });
  }
  get username() {
    return this.#url.username;
  }
  set username(value) {
    if (this.#named()) this.#url.username = percent(`${value}`, USER);
  }
  get password() {
    return this.#url.password;
  }
  set password(value) {
    if (this.#named()) this.#url.password = percent(`${value}`, USER);
  }
  /** Whether it has a host that takes a user and a port. */
  #named() {
    return Boolean(this.#url.host) && this.#url.scheme !== "file:";
  }
  get host() {
    return hostText(this.#url);
  }
  set host(value) {
    this.#setHost(`${value}`, true);
  }
  get hostname() {
    return this.#url.host ?? "";
  }
  set hostname(value) {
    this.#setHost(`${value}`, false);
  }
  #setHost(value, withPort) {
    if (typeof this.#url.path === "string") return;
    const [authority] = clean(value).split(special(this.#url) ? /[/\\?#]/ : /[/?#]/);
    let port;
    this.#set((url) => {
      if (url.scheme === "file:") {
        url.host = authority && hostOf(authority, true);
        if (url.host === "localhost") url.host = "";
        return;
      }
      if (authority === "" && (url.username || url.password || url.port !== null)) invalid();
      port = readHost(url, authority);
      if (port !== undefined && !withPort) invalid();
    });
    // A host stays when the port after it is wrong.
    if (withPort && port) this.#set((url) => readPort(url, /^\d*/.exec(port)[0]));
  }
  get port() {
    return this.#url.port === null ? "" : `${this.#url.port}`;
  }
  set port(value) {
    if (!this.#named()) return;
    if (`${value}` === "") this.#url.port = null;
    else this.#set((url) => readPort(url, /^\d*/.exec(clean(`${value}`))[0]));
  }
  get pathname() {
    return pathText(this.#url);
  }
  set pathname(value) {
    if (typeof this.#url.path === "string") return;
    this.#set((url) => {
      url.path = [];
      // Here `?` and `#` are characters of the path.
      const path = clean(`${value}`);
      if (path === "" && url.host === null) url.path.push("");
      else if (/^[/\\]/.test(path) && (special(url) || path[0] === "/")) readPath(url, path);
      else if (path !== "" || special(url)) readPath(url, `/${path}`);
    });
  }
  get search() {
    return this.#url.query ? `?${this.#url.query}` : "";
  }
  set search(value) {
    const query = clean(`${value}`).replace(/^\?/, "");
    this.#url.query = `${value}` === "" ? null : readQuery(this.#url, query);
    this.#refill();
  }
  get searchParams() {
    if (!this.#params) {
      this.#params = new URLSearchParams();
      this.#refill();
      follow(this.#params, () => {
        this.#url.query = `${this.#params}` || null;
      });
    }
    return this.#params;
  }
  #refill() {
    if (this.#params) refill(this.#params, this.#url.query ?? "");
  }
  get hash() {
    return this.#url.fragment ? `#${this.#url.fragment}` : "";
  }
  set hash(value) {
    const fragment = clean(`${value}`).replace(/^#/, "");
    this.#url.fragment = `${value}` === "" ? null : percent(fragment, FRAGMENT);
  }
  toString() {
    return this.href;
  }
  toJSON() {
    return this.href;
  }
}
