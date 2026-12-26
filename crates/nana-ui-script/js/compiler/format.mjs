// Which version of this directory made a build. `build.rs` of
// nana-ui-script-engine counts the same way, and a build of another version is
// refused.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { runtime } from "./app.mjs";

const collect = (dir, prefix) =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const name = prefix + entry.name;
    if (entry.isDirectory()) return entry.name === "node_modules" ? [] : collect(join(dir, entry.name), `${name}/`);
    return /\.(js|mjs|vue)$/.test(name) ? [name] : [];
  });

// FNV-1a, 64 bits.
let hash = 0xcbf29ce484222325n;
for (const name of collect(runtime, "").sort()) {
  const text = readFileSync(join(runtime, name), "utf8").replaceAll("\r\n", "\n");
  for (const byte of Buffer.from(`${name}\0${text}\0`)) {
    hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
  }
}

export const FORMAT = hash.toString(16).padStart(16, "0");
