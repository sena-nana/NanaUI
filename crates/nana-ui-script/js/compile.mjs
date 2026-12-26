#!/usr/bin/env node
// Compiles an application's entry script, its `.vue` files and what they
// import into the files nana-ui-script runs:
//
//   scripts.js     the scripts (with everything they import in a release)
//   vendor.js      development only: `vue`, `pinia`, … apart from the scripts
//   templates.js   the templates: expressions as functions, structure as data
//   *.js.map       for errors to name the files these came from
//   manifest.json  tags, attributes and styles, for nana-ui-script-build
//
//   nana-script <entry> --out <dir> [--dev] [--watch]
//
// Scripts and expressions are compiled by Vue's own compiler.
import { createHash } from "node:crypto";
import { mkdirSync, renameSync, watch, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { out, root, watching } from "./compiler/app.mjs";
import { build } from "./compiler/bundle.mjs";
import { CompileError } from "./compiler/names.mjs";

const last = new Map();
async function run() {
  const began = performance.now();
  const files = await build();
  mkdirSync(out, { recursive: true });
  const changed = [];
  for (const [name, text] of Object.entries(files)) {
    const hash = createHash("sha256").update(text).digest("hex");
    if (last.get(name) === hash) continue;
    last.set(name, hash);
    changed.push(name);
    // Renamed into place, so a watcher never reads half a file.
    writeFileSync(join(out, `${name}.new`), text);
    renameSync(join(out, `${name}.new`), join(out, name));
  }
  // Last, and alone: what a running application watches.
  if (watching && changed.length) writeFileSync(join(out, "stamp"), [...last.values()].join("\n"));
  const took = (performance.now() - began).toFixed(0);
  console.log(`nana-script: ${changed.join(", ") || "nothing changed"} (${took} ms)`);
}

const report = (error) => {
  const messages = error.errors?.map((e) => e.detail?.message ?? `${e.location?.file ?? ""}:${e.location?.line ?? ""}: ${e.text}`);
  console.error(messages?.join("\n") ?? (error instanceof CompileError ? error.message : error.stack));
};

if (watching) {
  await run().catch(report);
  let timer;
  watch(root, { recursive: true }, (_, file) => {
    if (!/\.(vue|[jt]s|css|s[ac]ss|less|styl|html)$/.test(file ?? "") || resolve(root, file).startsWith(out)) return;
    clearTimeout(timer);
    timer = setTimeout(() => run().catch(report), 10);
  });
} else {
  try {
    await run();
  } catch (error) {
    report(error);
    process.exitCode = 1;
  }
}
