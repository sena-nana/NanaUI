// What a browser answers, checked in the engine.
import { reactive, ref } from "vue";

const json = (value: unknown) => JSON.stringify(value);
function is(what: string, got: unknown, wanted: unknown) {
  if (json(got) !== json(wanted)) console.error(`${what}: ${json(got)}, not ${json(wanted)}`);
}
/** The error of `run`, as `Name: message`. */
async function fails(run: () => unknown) {
  try {
    await run();
  } catch (error) {
    return (error as Error).name;
  }
  return "nothing";
}

const URLS: [string, string | undefined, string | null][] = [
  ["HTTP://User:Pa%20ss@EXAMPLE.com:80/a/./b/../c?q=1#f", undefined, "http://User:Pa%20ss@example.com/a/c?q=1#f"],
  ["../x?y", "https://a.b/c/d/e", "https://a.b/c/x?y"],
  ["//c.d:8080/p", "https://a.b/", "https://c.d:8080/p"],
  ["?only", "https://a.b/c#f", "https://a.b/c?only"],
  ["https:\\\\a.b\\c", undefined, "https://a.b/c"],
  ["https://中文.测试/路径?键=值#片", undefined, "https://xn--fiq228c.xn--0zwm56d/%E8%B7%AF%E5%BE%84?%E9%94%AE=%E5%80%BC#%E7%89%87"],
  ["http://0x7f.1/", undefined, "http://127.0.0.1/"],
  ["http://[1:0:0:0:2:0:0:0]/", undefined, "http://[1::2:0:0:0]/"],
  ["http://[::ffff:1.2.3.4]/", undefined, "http://[::ffff:102:304]/"],
  ["http://[1:0:0:2:0:0:0:3]/", undefined, "http://[1:0:0:2::3]/"],
  ["file:///C|/a/../../b", undefined, "file:///C:/b"],
  ["mailto:a@b.c", undefined, "mailto:a@b.c"],
  ["x", undefined, null],
  ["https://a b/", undefined, null],
  ["https://a:99999/", undefined, null],
  ["http://1.2.3.256/", undefined, null],
  ["https://", undefined, null],
];

function urls() {
  for (const [input, base, href] of URLS) is(`URL ${input}`, URL.parse(input, base)?.href ?? null, href);
  is("canParse", [URL.canParse("/a"), URL.canParse("/a", "https://b.c")], [false, true]);

  const url = new URL("https://a.b/c?x=1");
  url.searchParams.append("名", "a b&");
  is("params write the URL", url.search, "?x=1&%E5%90%8D=a+b%26");
  url.search = "?y=%ZZ+2";
  is("the URL writes params", [...url.searchParams], [["y", "%ZZ 2"]]);
  url.host = "c.d:81";
  url.pathname = "e f";
  url.hash = "";
  url.port = "x";
  url.protocol = "ftp";
  is("setters", `${url}`, "ftp://c.d:81/e%20f?y=%ZZ+2");
  is("origin", [url.origin, new URL("data:a").origin], ["ftp://c.d:81", "null"]);
  is("as JSON", { url: new URL("https://a.b") }, { url: "https://a.b/" });

  const params = new URLSearchParams({ b: "2", a: "1" });
  params.append("b", "3");
  params.sort();
  is("params", [`${params}`, params.get("b"), params.getAll("b"), params.size, params.has("b", "4")], ["a=1&b=2&b=3", "2", ["2", "3"], 3, false]);
  params.set("b", "é~*");
  params.delete("a");
  is("params set", `${params}`, "b=%C3%A9%7E*");
  // In a browser too, `reactive` leaves these alone.
  is("not made reactive", ref(url).value === url && reactive({ url }).url === url, true);
}

async function text() {
  const encoder = new TextEncoder();
  is("encode", [...encoder.encode("a中😀\ud800")], [97, 228, 184, 173, 240, 159, 152, 128, 239, 191, 189]);
  is("encodeInto", encoder.encodeInto("a中b", new Uint8Array(3)), { read: 1, written: 1 });
  const decode = (...bytes: number[]) => new TextDecoder().decode(new Uint8Array(bytes));
  is("decode", decode(0xef, 0xbb, 0xbf, 228, 184, 173), "中");
  is("decode what is broken", decode(97, 0xff, 0xe4, 0xb8, 98, 0xf0, 0x9f, 0x98, 0xc0, 0x80), "a\ufffd\ufffdb\ufffd\ufffd\ufffd");
  is("fatal", await fails(() => new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array([0xff]))), "TypeError");
  is("other encodings", await fails(() => new TextDecoder("gbk")), "RangeError");
  const stream = new TextDecoder();
  const parts = [[0xe4], [0xb8, 0xad, 0xf0], [0x9f, 0x98, 0x80], [0xe4]];
  const read = parts.map((part) => stream.decode(new Uint8Array(part), { stream: true }));
  is("stream", [...read, stream.decode()], ["", "中", "😀", "", "\ufffd"]);
}

async function clones() {
  const shared = { deep: [1, , 3] };
  const from = { date: new Date(0), map: new Map([["k", shared]]), set: new Set([shared]), bytes: new Uint8Array([1, 2]), self: null as unknown };
  from.self = from;
  const to = structuredClone(from);
  is("clone", [to.self === to, to.map.get("k") === [...to.set][0], to.map.get("k") !== shared, to.date.getTime(), [...to.bytes], 1 in shared.deep], [true, true, true, 0, [1, 2], false]);
  is("clone of an error", structuredClone(new RangeError("far")) instanceof RangeError, true);
  is("no clone", await fails(() => structuredClone({ run() {} })), "DataCloneError");
  const buffer = new ArrayBuffer(4);
  is("transfer", [structuredClone(buffer, { transfer: [buffer] }).byteLength, buffer.byteLength], [4, 0]);
}

async function aborts() {
  const controller = new AbortController();
  const { signal } = controller;
  const heard: string[] = [];
  signal.onabort = () => heard.push("on");
  signal.addEventListener("abort", (event) => heard.push(event.type), { once: true });
  const any = AbortSignal.any([new AbortController().signal, signal]);
  controller.abort();
  controller.abort("again");
  is("abort", [heard, signal.aborted, signal.reason.name, any.reason === signal.reason], [["on", "abort"], true, "AbortError", true]);
  is("throwIfAborted", await fails(() => AbortSignal.abort().throwIfAborted()), "AbortError");
  const timeout = AbortSignal.timeout(1);
  await new Promise((resolve) => timeout.addEventListener("abort", resolve));
  is("timeout", timeout.reason.name, "TimeoutError");

  const target = new EventTarget();
  const event = new Event("x", { cancelable: true });
  target.addEventListener("x", (heard) => heard.preventDefault());
  is("events", [target.dispatchEvent(event), event.defaultPrevented, event.target === target], [false, true, true]);
}

async function bodies() {
  const headers = new Headers([["X-B", " 1 "], ["x-b", "2"], ["A", "3"]]);
  is("headers", [[...headers], headers.get("X-b"), headers.get("none")], [[["a", "3"], ["x-b", "1, 2"]], "1, 2", null]);
  is("a bad header", await fails(() => new Headers({ "a b": "1" })), "TypeError");
  const response = new Response("{}");
  const twin = response.clone();
  is("json", [await response.json(), response.bodyUsed, twin.bodyUsed], [{}, true, false]);
  is("read twice", await fails(() => response.text()), "TypeError");
  is("a string's type", twin.headers.get("content-type"), "text/plain;charset=UTF-8");
  const made = Response.json({ a: 1 }, { status: 201 });
  is("Response.json", [made.ok, made.status, made.headers.get("content-type")], [true, 201, "application/json"]);
  is("a body on GET", await fails(() => new Request("https://a.b", { body: "x" })), "TypeError");
  is("a relative URL", await fails(() => fetch("/x")), "TypeError");
  const request = new Request("https://a.b", { method: "post", body: "x" });
  const moved = new Request(request, { headers: { b: "1" } });
  is("a request from another", [moved.method, moved.url, request.bodyUsed, await moved.text()], ["POST", "https://a.b/", true, "x"]);
}

const API = "https://api.test";

async function fetches() {
  const sent = await fetch(new URL("/echo?a=1#part", API), {
    method: "post",
    headers: { "X-Key": "k", Host: "ignored" },
    body: JSON.stringify({ 名: 1 }),
  });
  is("the response", [sent.ok, sent.status, sent.statusText, sent.url, sent.headers.get("Content-Type"), sent.redirected], [true, 200, "OK", `${API}/echo?a=1`, "application/json", false]);
  is("the request", await sent.json(), {
    url: `${API}/echo?a=1#part`,
    method: "POST",
    headers: [["content-type", "text/plain;charset=UTF-8"], ["x-key", "k"]],
    body: '{"名":1}',
  });
  const form = await fetch(`${API}/echo`, { method: "PUT", body: new URLSearchParams({ a: "b c" }) });
  is("a form", (await form.json()).body, "a=b+c");

  const bytes = new Uint8Array([0, 255, 128, 10]);
  const same = await fetch(`${API}/bytes`, { method: "POST", body: bytes });
  is("bytes", [...new Uint8Array(await same.arrayBuffer())], [...bytes]);
  const large = await (await fetch(`${API}/large`)).arrayBuffer();
  is("many bytes", [large.byteLength, new Uint8Array(large).at(-1)], [4 << 20, 255]);
  const marked = await fetch(`${API}/marked`);
  is("a byte order mark", [(await marked.clone().arrayBuffer()).byteLength, await marked.text()], [4, "a"]);

  const missing = await fetch(`${API}/missing`);
  is("404", [missing.ok, missing.status, await missing.text()], [false, 404, "gone"]);
  is("204", await (await fetch(`${API}/empty`)).text(), "");

  const failed = await fetch(`${API}/down`).catch((error) => error);
  is("no network", [failed.name, failed.message, failed instanceof TypeError], ["TypeError", "connection refused", true]);
  is("a failure says who asked", failed.stack.includes("scripts.js"), true);

  const controller = new AbortController();
  const waiting = fetch(`${API}/slow`, { signal: controller.signal });
  setTimeout(() => controller.abort(), 20);
  is("an aborted request", await fails(() => waiting), "AbortError");
  is("aborted before", await fails(() => fetch(`${API}/echo`, { signal: AbortSignal.abort() })), "AbortError");
  is("out of time", await fails(() => fetch(`${API}/slow`, { signal: AbortSignal.timeout(20) })), "TimeoutError");

  const many = await Promise.all(Array.from({ length: 12 }, (_, at) => fetch(`${API}/count?${at}`).then((r) => r.json())));
  is("no more at once than the policy says", Math.max(...many) <= 2, true);
}

export async function all() {
  urls();
  await text();
  await clones();
  await aborts();
  await bodies();
  await fetches();
}
