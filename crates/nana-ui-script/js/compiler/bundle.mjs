// All files of a build, by name.
import { readFileSync } from "node:fs";
import { basename, dirname, join, relative } from "node:path";
import { FORMAT } from "../protocol.js";
import { dev, entry, esbuild, modules, root, runtime, sfc } from "./app.mjs";
import { component, moduleOf } from "./component.mjs";
import { Computed } from "./computed.mjs";
import { nameOf } from "./expressions.mjs";
import { givenBy, looks } from "./manifest.mjs";
import { inline, unmark } from "./maps.mjs";
import { classesIn, pascal } from "./names.mjs";
import { Template } from "./template.mjs";
import { WEB, webIn, webModule } from "./web.mjs";

const isRelative = (path) => /^[./]/.test(path) || /^[A-Za-z]:/.test(path);

/** The names `program` gives components: `app.component("Name", …)`, and
 * those in a `components: {}`. */
function registrations(program) {
  const [everywhere, here] = [[], []];
  sfc.walk(program, {
    enter: (node) => {
      if (node.type === "CallExpression" && node.callee.type === "MemberExpression") {
        const [name] = node.arguments;
        if (node.callee.property.name === "component" && name?.type === "StringLiteral") everywhere.push(name.value);
      } else if (node.type === "ObjectProperty" && nameOf(node) === "components") {
        if (node.value.type === "ObjectExpression") here.push(...node.value.properties.map((p) => p.key && nameOf(p)));
      }
    },
  });
  return { everywhere, here: here.filter(Boolean) };
}

export async function build() {
  const components = new Map();
  const vendored = new Set();
  const computed = new Computed();
  // Names of `app.component(…)`, wherever it is called.
  const registered = new Set();
  const walked = new Map();
  /** Read what a script says to templates; once, although a release may
   * bundle twice. */
  const script = (key, content) => {
    if (!walked.has(key)) {
      const program = sfc.babelParse(content, { sourceType: "module", plugins: ["typescript"] }).program;
      computed.walk(program);
      const { everywhere, here } = registrations(program);
      for (const name of everywhere) registered.add(name);
      walked.set(key, here);
    }
    return walked.get(key);
  };

  const vue = {
    name: "nana-vue",
    setup(build) {
      build.onLoad({ filter: /\.vue$/ }, ({ path }) => {
        const made = component(path);
        made.local = made.scripts.flatMap((content, at) => script(`${path}#${at}`, content));
        components.set(made.id, made);
        return { contents: moduleOf(made), loader: "ts", resolveDir: dirname(path) };
      });
      // The application's own modules, for what they give templates.
      build.onLoad({ filter: /\.[jt]s$/, namespace: "file" }, ({ path }) => {
        if (!path.includes("node_modules") && !relative(root, path).startsWith("..")) {
          try {
            script(path, readFileSync(path, "utf8"));
          } catch {
            // esbuild says it better.
          }
        }
        return undefined;
      });
    },
  };
  const shims = (web) => ({
    name: "nana-shims",
    setup(build) {
      build.onResolve({ filter: /^nana:web$/ }, ({ path }) => ({ path, namespace: "nana-web" }));
      build.onLoad({ filter: /./, namespace: "nana-web" }, () => ({ contents: webModule(web), resolveDir: runtime }));
      build.onResolve({ filter: /^vue$/ }, () => ({ path: join(runtime, "vue.js") }));
      build.onResolve({ filter: /^@nanaui\/script$/ }, () => ({ path: join(runtime, "host.js") }));
    },
  });
  const vendor = {
    name: "nana-vendor",
    setup(build) {
      build.onResolve({ filter: /./ }, (args) => {
        if (args.kind === "entry-point" || isRelative(args.path)) return undefined;
        vendored.add(args.path);
        return { path: args.path, namespace: "nana-vendored" };
      });
      build.onLoad({ filter: /./, namespace: "nana-vendored" }, ({ path }) => ({
        contents: `module.exports = globalThis.__nana_vendor[${JSON.stringify(path)}]`,
      }));
    },
  };
  const files = {};
  const bundle = async (name, contents, plugins) => {
    const result = await esbuild.build({
      stdin: { contents, resolveDir: root, sourcefile: "nana-entry.js" },
      bundle: true,
      write: false,
      // So the map names files as template errors do.
      outfile: join(root, name),
      sourcemap: name === "vendor.js" ? false : "external",
      sourcesContent: false,
      format: "iife",
      target: "es2022",
      legalComments: "none",
      logLevel: "silent",
      minify: !dev,
      nodePaths: modules,
      define: {
        "process.env.NODE_ENV": dev ? '"development"' : '"production"',
        __VUE_OPTIONS_API__: "true",
        __VUE_PROD_DEVTOOLS__: "false",
        __VUE_PROD_HYDRATION_MISMATCH_DETAILS__: "false",
      },
      plugins,
    });
    for (const { path, text } of result.outputFiles) files[basename(path)] = text;
  };

  const start = `import ${JSON.stringify(entry)};`;
  if (dev) {
    await bundle("scripts.js", start, [vendor, vue]);
    const names = [...new Set(["vue", ...vendored])].sort();
    const lines = names.map((name, at) => `import * as m${at} from ${JSON.stringify(name)};`);
    const table = names.map((name, at) => `${JSON.stringify(name)}:{__esModule:true,...m${at}}`);
    const contents = `import "nana:web";${lines.join("")}globalThis.__nana_vendor={${table}};`;
    await bundle("vendor.js", contents, [shims(Object.values(WEB).flat())]);
  } else {
    await bundle("scripts.js", start, [shims([]), vue]);
    const used = webIn(files["scripts.js"]);
    if (used.length) await bundle("scripts.js", `import "nana:web";${start}`, [shims(used), vue]);
  }

  // Now that every script was seen: a template may name a component that one
  // of them registers.
  const ids = [...components.keys()].sort();
  const templates = ids.map((id) => {
    const { template, styles, local, isOwn, builtin } = components.get(id);
    const { content, start, id: from } = template ?? { content: "", start: { line: 1, column: 1 }, id };
    computed.template(content);
    const bindings = components.get(id).compiled.bindings ?? {};
    const names = new Set([...registered, ...local, ...builtin]);
    const classes = styles.flatMap(({ content }) => classesIn(content));
    const self = pascal(basename(id, ".vue"));
    return new Template(from, content, start, { bindings, registered: names, self, own: isOwn, classes }, computed);
  });
  const table = ids.map((id, at) => `${JSON.stringify(id)}:${templates[at].js()}`).join(",\n");
  const helpers = [
    "camelize", "component", "isRef", "normalizeClass", "renderList", "styleOf", "toDisplayString", "toHandlerKey",
    "toHandlers", "unref",
  ];
  const alias = helpers.map((name) => `${name}:_${name}`).join(",");
  const code = `((h)=>{const {${alias}}=h;__nana.templates({${table}})})(__nana.helpers);`;
  const plain = unmark(code);
  const { code: js, map } = await esbuild.transform(plain.code + inline(plain.map), {
    loader: "ts",
    sourcemap: "external",
    sourcesContent: false,
    target: "es2022",
    minify: !dev,
    treeShaking: false,
  });
  files["templates.js"] = js;
  files["templates.js.map"] = map;
  const manifest = {
    format: FORMAT,
    components: Object.fromEntries(ids.map((id, at) => [id, looks(components.get(id), templates[at])])),
    given: givenBy(templates, computed),
    ...computed.manifest(),
  };
  files["manifest.json"] = `${JSON.stringify(manifest, null, 1)}\n`;
  return files;
}
