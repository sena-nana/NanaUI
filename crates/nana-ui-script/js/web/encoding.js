// UTF-8. The engine has no codec, but its base64 and URI functions are
// native, and passing whole strings through them is many times faster than
// a loop over bytes. A "binary" string holds one byte a character.

export const encode = (text) => Uint8Array.fromBase64(btoa(unescape(encodeURIComponent(text.toWellFormed()))));

// Sequences, whole or as far as they are right: one U+FFFD each.
const SEQUENCE =
  /[\xc2-\xdf][\x80-\xbf]?|\xe0(?:[\xa0-\xbf][\x80-\xbf]?)?|[\xe1-\xec\xee\xef][\x80-\xbf]{0,2}|\xed(?:[\x80-\x9f][\x80-\xbf]?)?|\xf0(?:[\x90-\xbf][\x80-\xbf]{0,2})?|[\xf1-\xf3][\x80-\xbf]{0,3}|\xf4(?:[\x80-\x8f][\x80-\xbf]{0,2})?|[\x80-\xff]/g;
const whole = (part) => part.length === (part < "\xc2" ? 0 : part < "\xe0" ? 2 : part < "\xf0" ? 3 : part < "\xf5" ? 4 : 0);

/** A binary string as text; `null` when it is not UTF-8 and must be. */
export function decodeBinary(binary, fatal = false) {
  try {
    return decodeURIComponent(escape(binary));
  } catch {
    if (fatal) return null;
    return binary.replace(SEQUENCE, (part) => (whole(part) ? decodeURIComponent(escape(part)) : "\ufffd"));
  }
}

const bytesOf = (data) =>
  ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : new Uint8Array(data);

export const decode = (bytes) => decodeBinary(atob(bytes.toBase64()));

export class TextEncoder {
  get [Symbol.toStringTag]() {
    return "TextEncoder";
  }
  get encoding() {
    return "utf-8";
  }
  encode(text = "") {
    return encode(String(text));
  }
  encodeInto(text, target) {
    let read = 0;
    let written = 0;
    for (const char of String(text)) {
      const bytes = encode(char);
      if (written + bytes.length > target.length) break;
      target.set(bytes, written);
      written += bytes.length;
      read += char.length;
    }
    return { read, written };
  }
}

export class TextDecoder {
  #fatal;
  #ignoreBOM;
  #rest = "";
  #started = false;

  constructor(label = "utf-8", { fatal = false, ignoreBOM = false } = {}) {
    if (!/^\s*(utf-?8|unicode-1-1-utf-8)\s*$/i.test(label)) {
      throw new RangeError(`TextDecoder: only utf-8 is supported, not "${label}"`);
    }
    this.#fatal = Boolean(fatal);
    this.#ignoreBOM = Boolean(ignoreBOM);
  }
  get [Symbol.toStringTag]() {
    return "TextDecoder";
  }
  get encoding() {
    return "utf-8";
  }
  get fatal() {
    return this.#fatal;
  }
  get ignoreBOM() {
    return this.#ignoreBOM;
  }
  decode(data = new Uint8Array(), { stream = false } = {}) {
    let binary = this.#rest + atob(bytesOf(data).toBase64());
    this.#rest = "";
    if (stream) {
      // The next chunk may complete the last sequence.
      const last = binary.slice(-3).match(SEQUENCE)?.at(-1);
      if (last > "\xc1" && last < "\xf5" && !whole(last) && binary.endsWith(last)) {
        this.#rest = last;
        binary = binary.slice(0, -last.length);
      }
    }
    let text = decodeBinary(binary, this.#fatal);
    if (text === null) {
      this.#started = false;
      this.#rest = "";
      throw new TypeError("TextDecoder: the data is not valid utf-8");
    }
    if (!this.#started && !this.#ignoreBOM && text.startsWith("\ufeff")) text = text.slice(1);
    this.#started = stream && (this.#started || binary.length > 0);
    return text;
  }
}
