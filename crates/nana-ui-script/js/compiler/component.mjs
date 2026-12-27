// A `.vue` file as a module, and what its other blocks hold.
import { readFileSync } from "node:fs";
import { basename, dirname, relative, resolve } from "node:path";
import { app, dev, root, sfc } from "./app.mjs";
import { BUILTIN, fileOf, isBuiltin } from "./builtin.mjs";
import { nameOf } from "./expressions.mjs";
import { inline } from "./maps.mjs";
import { CompileError, classesIn, hyphenate } from "./names.mjs";

/** A block of an SFC as text: its own, or the file it names. */
function block({ content, src, loc }, id, path) {
  if (!src) return { content, id, path, start: loc.start };
  const from = resolve(dirname(path), src);
  try {
    const at = relative(root, from).replaceAll("\\", "/");
    return { content: readFileSync(from, "utf8"), id: at, path: from, start: { line: 1, column: 1 } };
  } catch {
    throw new CompileError(`${id}:${loc.start.line}: there is no file ${src}`);
  }
}

/** The CSS of a `<style>`, whose `lang` the application has a package for. */
function css(style, id, path) {
  const { content, start, path: from } = block(style, id, path);
  if (!style.lang || style.lang === "css") return { content, line: start.line };
  const options = { filename: from, source: content, id, preprocessLang: style.lang, preprocessCustomRequire: app };
  const { code, errors } = sfc.compileStyle(options);
  if (errors.length) throw new CompileError(`${id}:${start.line}: <style lang="${style.lang}">: ${errors[0].message}`);
  return { content: code, line: start.line };
}

/** Whether what a script exports as its component has a `render`. */
function hasRender(content) {
  const { program } = sfc.babelParse(content, { sourceType: "module", plugins: ["typescript"] });
  const made = program.body.find(({ type }) => type === "ExportDefaultDeclaration")?.declaration;
  const options = made?.type === "CallExpression" ? made.arguments[0] : made;
  return Boolean(options && options.type === "ObjectExpression" && options.properties.some((p) => p.key && nameOf(p) === "render"));
}

/** A `.vue` file, its script compiled. */
export function component(path) {
  const id = isBuiltin(path) ? `nana:${basename(path)}` : relative(root, path).replaceAll("\\", "/");
  const { descriptor, errors } = sfc.parse(readFileSync(path, "utf8"), { filename: path });
  if (errors.length) throw new CompileError(`${id}: ${errors[0].message}`);
  const script = descriptor.scriptSetup ?? descriptor.script;
  if (script && !/^(ts|js)$/.test(script.lang ?? "js")) {
    throw new CompileError(`${id}: lang="${script.lang}" is for nana-ui-sfc, not this compiler`);
  }
  if (descriptor.cssVars.length) {
    throw new CompileError(`${id}: v-bind(${descriptor.cssVars[0]}) in <style>: a stylesheet is compiled; use :style`);
  }
  if (!descriptor.template && script && hasRender(script.content)) {
    throw new CompileError(`${id}: a render function makes DOM elements; what a component shows here is its <template>`);
  }
  const compiled = script
    ? sfc.compileScript(descriptor, { id, inlineTemplate: false, isProd: !dev, genDefaultAs: "__sfc" })
    : { content: "const __sfc = {};", bindings: {} };
  const template = descriptor.template ? block(descriptor.template, id, path) : null;
  if (descriptor.template && (descriptor.template.lang ?? "html") !== "html") {
    throw new CompileError(`${id}: <template lang="${descriptor.template.lang}"> is not supported`);
  }
  const styles = descriptor.styles.map((style) => ({ ...css(style, id, path), module: style.module }));
  const scripts = [descriptor.script, descriptor.scriptSetup].filter(Boolean).map(({ content }) => content);
  // A name of the script's, other than one Vue has.
  const isOwn = (name) =>
    Boolean(compiled.bindings?.[name]?.startsWith("setup")) && compiled.imports?.[name]?.source !== "vue";
  const wanted = (name) => new RegExp(`<(${name}|${hyphenate(name)})[\\s/>]`).test(template?.content ?? "");
  const builtin = BUILTIN.filter((name) => wanted(name) && !isOwn(name));
  return { id, template, styles, scripts, compiled, isOwn, builtin };
}

/** The module of a `.vue` file. */
export function moduleOf({ id, styles, compiled, builtin }) {
  // A class keeps its name: it is its component's own anyway.
  const modules = styles
    .filter((style) => style.module)
    .map(({ module, content }) => [
      module === true ? "$style" : module,
      Object.fromEntries(classesIn(content).map((name) => [name, name])),
    ]);
  const lines = [compiled.content, `__sfc.__nana = ${JSON.stringify(id)};`, "__sfc.render ??= () => null;"];
  if (modules.length) lines.push(`__sfc.__cssModules = ${JSON.stringify(Object.fromEntries(modules))};`);
  for (const name of builtin) {
    lines.push(`import __${name} from ${JSON.stringify(fileOf(name))};`);
  }
  if (builtin.length) lines.push(`__sfc.__builtin = {${builtin.map((name) => `${name}:__${name}`)}};`);
  return `${lines.join("\n")}\nexport default __sfc;${compiled.map ? inline(compiled.map) : ""}`;
}
