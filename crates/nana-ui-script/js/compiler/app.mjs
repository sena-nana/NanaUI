// What this run compiles, and the application's own Vue and esbuild, so that
// it picks their versions.
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

/** Where the JS that a bundle takes from here is. */
export const runtime = join(dirname(fileURLToPath(import.meta.url)), "..");

const option = (name) => {
  const at = process.argv.indexOf(name);
  return at < 0 ? undefined : process.argv[at + 1];
};
export const entry = resolve(process.argv[2] ?? "");
export const out = resolve(option("--out") ?? "dist");
export const dev = process.argv.includes("--dev") || process.argv.includes("--watch");
export const watching = process.argv.includes("--watch");
export const root = dirname(entry);

export const app = createRequire(entry);
export const sfc = app("vue/compiler-sfc");
export const core = createRequire(app.resolve("vue"))("@vue/compiler-dom");
export const esbuild = app("esbuild");
export const modules = app.resolve.paths("vue").filter((path) => path.startsWith("/"));
