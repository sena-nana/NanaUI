// The globals of a browser that the engine lacks, for who uses them.

// A browser's globals the engine lacks, by the module of js/web that has them.
export const WEB = {
  abort: ["AbortController", "AbortSignal"],
  clone: ["structuredClone"],
  encoding: ["TextDecoder", "TextEncoder"],
  events: ["Event", "EventTarget"],
  fetch: ["fetch", "Headers", "Request", "Response"],
  url: ["URL", "URLSearchParams"],
};

/** The globals `code` may use: whatever way it does, their names are in it. */
export function webIn(code) {
  // Object URLs are a page's, and Pinia's devtools speak of them.
  const text = code.replace(/\bURL\.(create|revoke)ObjectURL\b/g, "");
  return Object.values(WEB)
    .flat()
    .filter((name) => new RegExp(`(?<![\\w$])${name}(?![\\w$])`).test(text));
}

/** A module that defines `names`, before the application's run. */
export function webModule(names) {
  const imports = Object.entries(WEB).map(([file, has]) => {
    const used = has.filter((name) => names.includes(name));
    return used.length ? `import { ${used} } from ${JSON.stringify(`./web/${file}.js`)};\n` : "";
  });
  return `${imports.join("")}Object.assign(globalThis, { ${names} });`;
}
