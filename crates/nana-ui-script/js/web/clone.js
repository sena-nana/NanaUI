const ERRORS = { Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError };

export function structuredClone(value, { transfer = [] } = {}) {
  // Every object once, so that shared and circular ones stay so.
  const made = new Map();
  for (const buffer of transfer) {
    if (!(buffer instanceof ArrayBuffer)) throw refused(buffer);
    made.set(buffer, buffer.transfer());
  }
  return copy(value, made);
}

const refused = (value) => new DOMException(`${typeof value === "symbol" ? "A symbol" : value} could not be cloned`, "DataCloneError");

function copy(value, made) {
  if (typeof value === "function" || typeof value === "symbol") throw refused(value);
  if (typeof value !== "object" || value === null) return value;
  if (made.has(value)) return made.get(value);
  const keep = (out) => {
    made.set(value, out);
    return out;
  };
  const fields = (out) => {
    for (const key of Object.keys(value)) out[key] = copy(value[key], made);
    return out;
  };
  if (Array.isArray(value)) return fields(keep(new Array(value.length)));
  if (value instanceof Date) return keep(new Date(value));
  if (value instanceof RegExp) return keep(new RegExp(value.source, value.flags));
  if (value instanceof Map) {
    const out = keep(new Map());
    for (const [key, item] of [...value]) out.set(copy(key, made), copy(item, made));
    return out;
  }
  if (value instanceof Set) {
    const out = keep(new Set());
    for (const item of [...value]) out.add(copy(item, made));
    return out;
  }
  if (value instanceof ArrayBuffer) return keep(value.slice());
  if (ArrayBuffer.isView(value)) {
    const buffer = copy(value.buffer, made);
    return keep(new value.constructor(buffer, value.byteOffset, value.length ?? value.byteLength));
  }
  if (value instanceof Error && !(value instanceof DOMException)) {
    const out = keep(new (ERRORS[value.name] ?? Error)(value.message));
    out.stack = value.stack;
    if (Object.hasOwn(value, "cause")) out.cause = copy(value.cause, made);
    return out;
  }
  if (/^\[object (Boolean|Number|String|BigInt)\]$/.test(Object.prototype.toString.call(value))) {
    return keep(Object(value.valueOf()));
  }
  // What holds more than its fields: promises, weak maps, URLs, …
  if (Object.prototype.toString.call(value) !== "[object Object]") throw refused(value);
  return fields(keep({}));
}
