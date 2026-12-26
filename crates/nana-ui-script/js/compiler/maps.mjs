// Source maps.

/** `map` as the comment that carries it. */
export const inline = (map) => `\n//# sourceMappingURL=data:application/json;base64,${Buffer.from(JSON.stringify(map)).toString("base64")}`;

/** A number of a source map. */
function vlq(number) {
  let rest = number < 0 ? (-number << 1) | 1 : number << 1;
  let out = "";
  do {
    const more = rest >>> 5;
    out += "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"[(rest & 31) | (more ? 32 : 0)];
    rest = more;
  } while (rest);
  return out;
}

/** `code` without its `\0file:line:column\0` marks, and a map made of them. */
export function unmark(code) {
  const sources = [];
  let last = [0, 0, 0];
  const lines = code.split("\n").map((text) => {
    const segments = [];
    let [clean, end, from] = ["", 0, 0];
    for (const mark of text.matchAll(/\0([^\0]*):(\d+):(\d+)\0/g)) {
      clean += text.slice(end, mark.index);
      end = mark.index + mark[0].length;
      const [, file, line, column] = mark;
      if (!sources.includes(file)) sources.push(file);
      const place = [sources.indexOf(file), line - 1, column - 1];
      segments.push([clean.length - from, ...place.map((n, at) => n - last[at])].map(vlq).join(""));
      [last, from] = [place, clean.length];
    }
    return { text: clean + text.slice(end), segments: segments.join(",") };
  });
  const mappings = lines.map(({ segments }) => segments).join(";");
  return { code: lines.map(({ text }) => text).join("\n"), map: { version: 3, sources, names: [], mappings } };
}
