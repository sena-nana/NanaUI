#!/usr/bin/env node
// Compiles an application's entry script, its `.vue` files and what they
// import into the files nana-ui-script runs:
//
//   scripts.js     the scripts (with everything they import in a release)
//   vendor.js      development only: `vue`, `pinia`, … apart from the scripts
//   templates.js   the templates: expressions as functions, structure as data
//   manifest.json  tags, attributes and styles, for nana-ui-script-build
//
//   nana-script <entry> --out <dir> [--dev] [--watch]
//
// Scripts and expressions are compiled by Vue's own compiler.
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, watch, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const option = (name) => {
  const at = process.argv.indexOf(name);
  return at < 0 ? undefined : process.argv[at + 1];
};
const entry = resolve(process.argv[2] ?? "");
const out = resolve(option("--out") ?? "dist");
const dev = process.argv.includes("--dev") || process.argv.includes("--watch");
const watching = process.argv.includes("--watch");
const root = dirname(entry);

// Vue and esbuild are the application's, so it picks their versions.
const app = createRequire(entry);
const sfc = app("vue/compiler-sfc");
const core = createRequire(app.resolve("vue"))("@vue/compiler-dom");
const esbuild = app("esbuild");
const modules = app.resolve.paths("vue").filter((path) => path.startsWith("/"));

const snake = (name) => name.replace(/-/g, "_").replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
const camelize = (name) => name.replace(/-(\w)/g, (_, c) => c.toUpperCase());
const pascal = (name) => name.replace(/(^|-)(\w)/g, (_, __, c) => c.toUpperCase());

class CompileError extends Error {}

// ---- What a `:style` may hold ----

/** What `:style`s get from scripts: property names, and every string. */
class Computed {
  constructor() {
    this.dynamic = false;
    this.used = false;
    // The names in `:style`s, and those in scripts.
    this.written = new Set();
    this.keys = new Set();
    this.words = new Set();
  }

  word(text) {
    text = text.trim();
    // Numbers with a unit and `#rrggbb` are read when they come.
    const read = /^[-+]?[\d.]+[a-z%]*$|^#[\da-f]+$/i;
    // What no CSS value looks like: code, a path, a part of a value.
    const value = /^[\w#(-](?:[ !#%(),\w+*/.-]|"[^"]*")*$/;
    if (text.split("(").length !== text.split(")").length) return;
    if (text.length <= 160 && value.test(text) && !read.test(text)) this.words.add(text);
  }

  /** `width: ${w}px; color: red`: the names, and values that are whole. */
  declarations(text) {
    for (const [, name, value] of text.matchAll(/([a-z][a-z-]*)\s*:\s*([^;]*)/g)) {
      this.keys.add(name);
      this.word(value);
    }
  }

  script(content) {
    const { program } = sfc.babelParse(content, { sourceType: "module", plugins: ["typescript"] });
    this.walk(program);
  }

  walk(root) {
    sfc.walk(root, {
      enter: (node) => {
        if (node.type === "StringLiteral") this.text(node.value);
        else if (node.type === "TemplateElement") this.text(node.value.cooked ?? "");
        else if (node.type === "ObjectProperty" && nameOf(node)) this.keys.add(hyphenate(nameOf(node)));
        // `style.width = …`
        else if (node.type === "AssignmentExpression" && node.left.type === "MemberExpression") {
          const { property, computed } = node.left;
          if (!computed || property.type === "StringLiteral") this.keys.add(hyphenate(property.name ?? property.value ?? ""));
        }
      },
    });
  }

  text(text) {
    this.word(text);
    if (text.includes(":")) this.declarations(text);
  }

  /** Strings in a template: attributes, and strings in expressions. */
  template(source) {
    for (const quoted of [/"([^"]*)"/g, /'([^'\n]*)'/g, /`([^`]*)`/g]) {
      for (const [, text] of source.matchAll(quoted)) this.word(text);
    }
  }

  manifest() {
    if (!this.used) return {};
    const keys = new Set([...this.written, ...(this.dynamic ? this.keys : [])]);
    return { style: { keys: [...keys].filter((name) => /^[a-z-]+$/.test(name)).sort(), words: [...this.words].sort() } };
  }
}

const hyphenate = (name) => name.replace(/\B([A-Z])/g, "-$1").toLowerCase();

const nameOf = ({ key, computed }) => (computed ? null : (key.name ?? (typeof key.value === "string" ? key.value : null)));

const bareNode = (node) => {
  while (/^(TSAsExpression|TSSatisfiesExpression|TSNonNullExpression|ParenthesizedExpression)$/.test(node.type)) node = node.expression;
  return node;
};

/**
 * The properties of a `:style` whose names are all written in it, as
 * `[key node, name, value node]`. `null` when some come from elsewhere.
 */
function styleObject(node) {
  node = bareNode(node);
  const all = (nodes) => {
    const parts = nodes.map(styleObject);
    return parts.includes(null) ? null : parts.flat();
  };
  switch (node.type) {
    case "ObjectExpression":
      if (!node.properties.every((p) => p.type === "ObjectProperty" && nameOf(p))) return null;
      return node.properties.map((p) => [p.key, hyphenate(nameOf(p)), bareNode(p.value)]);
    case "ArrayExpression":
      return node.elements.every(Boolean) ? all(node.elements) : null;
    case "ConditionalExpression":
      return all([node.consequent, node.alternate]);
    case "LogicalExpression":
      return node.operator === "&&" ? styleObject(node.right) : all([node.left, node.right]);
    case "NullLiteral":
    case "BooleanLiteral":
      return [];
    default:
      return node.type === "Identifier" && node.name === "undefined" ? [] : null;
  }
}

// ---- Event modifiers ----

const HELD = ["ctrl", "shift", "alt", "meta", "exact"];
// An event goes to the innermost control that takes it and to no other, so
// these ask for what is so already.
const ALREADY = ["stop", "self"];

function wrongModifier(name) {
  if (name === "prevent") return ".prevent: a control's event has no default action to prevent";
  if (name === "capture" || name === "passive") return `.${name}: an event does not pass through other elements`;
  if (/^(left|middle|right)$/.test(name)) return `.${name}: @click is the primary button, or its key`;
  return `.${name} is not a modifier here: controls have no key events, and Enter in a field is @submit`;
}

/** One component's template. */
class Template {
  constructor(id, source, start, bindings, computed) {
    this.computed = computed;
    this.id = id;
    this.start = start;
    this.bindings = bindings;
    this.blocks = [];
    this.ordinals = new Map();
    this.used = [];
    this.inline = [];
    this.locals = [];
    const parsed = core.baseParse(source, {
      prefixIdentifiers: true,
      isNativeTag: () => false,
      whitespace: "condense",
      expressionPlugins: ["typescript"],
      onError: (error) => this.fail(error.message, error.loc),
    });
    this.cx = core.createTransformContext(parsed, {
      prefixIdentifiers: true,
      bindingMetadata: bindings,
      expressionPlugins: ["typescript"],
      onError: (error) => this.fail(error.message, error.loc),
    });
    this.block(parsed.children);
  }

  at(loc) {
    const { line, column } = loc.start;
    const first = line === 1;
    return `${this.id}:${this.start.line + line - 1}:${first ? this.start.column + column - 1 : column}`;
  }

  fail(message, loc) {
    throw new CompileError(`${this.at(loc)}: ${message}`);
  }

  // ---- Expressions ----

  text(node) {
    if (typeof node === "string") return node;
    if (typeof node === "symbol") return `_${core.helperNameMap[node]}`;
    if (node.children && node.type === 8) return node.children.map((c) => this.text(c)).join("");
    if (node.type === 5) return `_toDisplayString(${this.text(node.content)})`;
    return node.isStatic ? JSON.stringify(node.content) : node.content;
  }

  expression(node) {
    if (node.nana) return node;
    const done = node.isStatic ? node : core.processExpression(node, this.cx);
    done.nana = true;
    return done;
  }

  code(node) {
    return this.text(this.expression(node));
  }

  params(node) {
    return core.processExpression(node, this.cx, true);
  }

  /** `body` as a function of its scope: `c` is the `args` of runtime.js. */
  fn(body) {
    const locals = this.locals.map((names, at) => `const [${names}]=$l[${at}].value;`).join("");
    const head = "(_ctx,_cache,$props,$setup,$data,$options,$l)=>";
    return locals ? `${head}{${locals}return (${body})}` : `${head}(${body})`;
  }

  // ---- Blocks ----

  /** Compile `nodes` as a block of its own; its index. */
  block(nodes) {
    const index = this.blocks.length;
    const block = { e: [], h: [], s: [], f: [], c: [], m: {} };
    this.blocks.push(block);
    block.n = this.nodes(nodes, block);
    return index;
  }

  within(params, names, run) {
    this.locals.push(names);
    for (const param of params) if (param) this.cx.addIdentifiers(param);
    const result = run();
    for (const param of params) if (param) this.cx.removeIdentifiers(param);
    this.locals.pop();
    return result;
  }

  slot(block, body) {
    return block.e.push(this.fn(body)) - 1;
  }

  site(block, fields) {
    return block.s.push(fields) - 1;
  }

  nodes(nodes, block) {
    const out = [];
    const kept = nodes.filter((node) => node.type !== 3);
    for (let at = 0; at < kept.length; at++) {
      const node = kept[at];
      if (node.type === 2 || node.type === 5) {
        const run = [node];
        while (kept[at + 1]?.type === 2 || kept[at + 1]?.type === 5) run.push(kept[++at]);
        if (run.every((part) => part.type === 2 && !part.content.trim())) continue;
        this.used.push({ tag: "Text", attrs: [], events: [], text: true, loc: this.at(node.loc) });
        out.push({ t: "Text", a: [["$text", ...this.content(run, block)]] });
        continue;
      }
      if (node.type !== 1) this.fail("unexpected node", node.loc);
      const condition = this.directive(node, "if");
      if (!condition) {
        out.push(this.element(node, block));
        continue;
      }
      const branches = [node];
      const tests = [this.code(condition.exp)];
      for (;;) {
        let next = at + 1;
        while (kept[next]?.type === 2 && !kept[next].content.trim()) next++;
        const other = kept[next]?.type === 1 && kept[next];
        const elseIf = other && this.directive(other, "else-if");
        if (!elseIf && !(other && this.directive(other, "else"))) break;
        branches.push(other);
        tests.push(elseIf ? this.code(elseIf.exp) : null);
        at = next;
        if (!elseIf) break;
      }
      const chain = tests.reduceRight(
        (rest, test, branch) => (test === null ? `${branch + 1}` : `(${test})?${branch + 1}:${rest}`),
        "0",
      );
      const slot = this.slot(block, chain);
      block.c.push(slot);
      const sites = branches.map((branch, index) =>
        this.site(block, { b: this.block(this.unwrapped(branch)), i: slot, v: index + 1 }),
      );
      out.push({ t: "$if", v: slot, s: sites });
    }
    return out;
  }

  /** What a branch shows: a `<template>`'s children, or the element. */
  unwrapped(node) {
    node.props = node.props.filter((p) => !(p.type === 7 && /^(if|else|else-if)$/.test(p.name)));
    return node.tag === "template" && !this.directive(node, "for") ? node.children : [node];
  }

  directive(node, name) {
    return node.props.find((prop) => prop.type === 7 && prop.name === name);
  }

  attribute(node, name) {
    return node.props.find(
      (prop) =>
        (prop.type === 6 && prop.name === name) ||
        (prop.type === 7 && prop.name === "bind" && prop.arg?.content === name),
    );
  }

  /** A literal or slot, as the tail of an attribute's tuple. */
  value(prop, block) {
    if (prop.type === 6) return [prop.value?.content ?? true, -1];
    const exp = prop.exp ?? core.createSimpleExpression(prop.arg.content, false, prop.loc);
    if (/^\s*(true|false|-?\d+(\.\d+)?|'[^'\\]*')\s*$/.test(exp.content ?? "")) {
      return [JSON.parse(exp.content.trim().replace(/^'|'$/g, '"')), -1];
    }
    return [null, this.slot(block, this.code(exp))];
  }

  content(run, block) {
    if (run.every((part) => part.type === 2)) {
      return [run.map((part) => part.content).join("").trim(), -1];
    }
    const parts = run.map((part, at) => {
      if (part.type === 5) return `_toDisplayString(${this.code(part.content)})`;
      let { content } = part;
      if (at === 0) content = content.trimStart();
      if (at === run.length - 1) content = content.trimEnd();
      return JSON.stringify(content);
    });
    return [null, this.slot(block, parts.join("+"))];
  }

  // ---- Elements ----

  element(node, block) {
    const loop = this.directive(node, "for");
    if (loop) return this.list(node, loop, block);
    if (node.tag === "template") this.fail("<template> needs v-if, v-for or v-slot", node.loc);
    if (node.tag === "slot") return this.outlet(node, block);
    if (node.tag === "Virtual") {
      const rows = node.children.filter((child) => child.type === 1);
      const inner = rows.length === 1 && this.directive(rows[0], "for");
      if (!inner) this.fail("<Virtual> holds one element with v-for", node.loc);
      const options = node.props.map((prop) => {
        if (prop.type !== 6) this.fail("<Virtual> takes plain attributes", prop.loc);
        return [snake(prop.name), prop.value?.content ?? true];
      });
      return { ...this.list(rows[0], inner, block), w: Object.fromEntries(options) };
    }
    const type = this.componentType(node);
    return type ? this.component(node, type, block) : this.control(node, block);
  }

  list(node, loop, block) {
    node.props = node.props.filter((prop) => prop !== loop);
    const { source, value, key, index } = loop.forParseResult;
    const from = this.code(source);
    const params = [value, key, index].map((param) => param && this.params(param));
    const names = params.map((param) => (param ? this.text(param) : "")).join(",");
    return this.within(params, names, () => {
      const keyed =
        this.attribute(node, "key") ??
        node.children.map((c) => c.type === 1 && this.attribute(c, "key")).find(Boolean);
      const by = keyed ? (keyed.type === 6 ? JSON.stringify(keyed.value.content) : this.code(keyed.exp)) : null;
      const outer = this.locals;
      this.locals = outer.slice(0, -1);
      const row = by === null ? "($a,$i)=>[$i,$a]" : `$a=>{const [${names}]=$a;return [${by},$a]}`;
      const slot = this.slot(block, `_renderList(${from},(...$a)=>$a).map(${row})`);
      this.locals = outer;
      block.f.push(slot);
      node.props = node.props.filter((prop) => prop !== keyed);
      const body = node.tag === "template" ? node.children : [node];
      const site = this.site(block, { b: this.block(body), l: slot });
      return { t: "$for", v: slot, s: site };
    });
  }

  componentType(node) {
    if (node.tag === "component") {
      const is = this.attribute(node, "is");
      if (is?.type !== 7) this.fail("<component> needs :is with an imported component", node.loc);
      node.props = node.props.filter((prop) => prop !== is);
      return this.code(is.exp);
    }
    const name = [node.tag, camelize(node.tag), pascal(node.tag)].find(
      (name) => name && this.bindings[name]?.startsWith("setup"),
    );
    return name && `$setup[${JSON.stringify(name)}]`;
  }

  handler(prop, node) {
    const modifiers = prop.modifiers.map((modifier) => modifier.content);
    for (const name of modifiers) {
      if (name === "once" || HELD.includes(name) || ALREADY.includes(name)) continue;
      this.fail(wrongModifier(name), prop.loc);
    }
    const [{ key, value }] = core.transformOn(prop, node, this.cx).props;
    return [key.content, this.fn(this.text(value)), modifiers.filter((name) => !ALREADY.includes(name))];
  }

  model(prop, node) {
    if (prop.modifiers.length) this.fail("v-model takes no modifiers", prop.loc);
    prop.exp = this.expression(prop.exp);
    const [value, update] = core.transformModel(prop, node, this.cx).props;
    if (!value) this.fail("v-model needs a ref or a property", prop.loc);
    return [value.key.content, this.text(value.value), update.key.content, this.fn(this.text(update.value))];
  }

  component(node, type, block) {
    const props = [];
    const on = {};
    for (const prop of node.props) {
      if (prop.type === 6) {
        this.noClass(prop.name, prop);
        props.push(`${JSON.stringify(prop.name)}:${JSON.stringify(prop.value?.content ?? "")}`);
      } else if (prop.name === "bind") {
        if (!prop.arg) props.push(`...(${this.code(prop.exp)})`);
        else {
          this.noClass(prop.arg.content, prop);
          const exp = prop.exp ?? core.createSimpleExpression(camelize(prop.arg.content), false, prop.loc);
          props.push(`${JSON.stringify(prop.arg.content)}:${this.code(exp)}`);
        }
      } else if (prop.name === "on") {
        const [name, handler, modifiers] = this.handler(prop, node);
        for (const { content } of prop.modifiers) {
          if (content !== "once") this.fail(`.${content}: ${prop.arg.content} is what a component emits, not input`, prop.loc);
        }
        // Vue's own `emit` knows the name.
        on[modifiers.length ? `${name}Once` : name] = handler;
      } else if (prop.name === "model") {
        const [name, value, event, update] = this.model(prop, node);
        props.push(`${JSON.stringify(name)}:${value}`);
        on[event] = update;
      } else if (prop.name !== "slot") {
        this.fail(`v-${prop.name} is not supported on a component`, prop.loc);
      }
    }
    const ordinal = this.ordinals.get(type) ?? 0;
    this.ordinals.set(type, ordinal + 1);
    const site = { c: this.fn(type), n: `${node.tag}#${ordinal}`, on, sl: {} };
    if (props.length) site.p = this.fn(`{${props.join(",")}}`);
    const index = this.site(block, site);
    const slots = node.children.filter((c) => c.type === 1 && c.tag === "template" && this.directive(c, "slot"));
    const rest = node.children.filter((c) => !slots.includes(c) && c.type !== 3 && !(c.type === 2 && !c.content.trim()));
    const add = (name, params, children) => {
      const param = params && this.params(params);
      site.sl[name] = this.within([param], param ? this.text(param) : "", () => this.block(children));
    };
    for (const slot of slots) {
      const at = this.directive(slot, "slot");
      add(at.arg?.content ?? "default", at.exp, slot.children);
    }
    if (rest.length) {
      const at = this.directive(node, "slot");
      add(at?.arg?.content ?? "default", at?.exp, rest);
    }
    return { t: "$open", s: index };
  }

  noClass(name, prop) {
    if (name === "class" || name === "style") {
      this.fail(`${name} is not supported on a component: put it on the component's own element`, prop.loc);
    }
  }

  outlet(node, block) {
    const props = [];
    let name = "default";
    for (const prop of node.props) {
      if (prop.type === 6) {
        if (prop.name === "name") name = prop.value.content;
        else props.push(`${JSON.stringify(prop.name)}:${JSON.stringify(prop.value?.content ?? "")}`);
      } else if (prop.name === "bind" && prop.arg) {
        props.push(`${JSON.stringify(camelize(prop.arg.content))}:${this.code(prop.exp)}`);
      } else this.fail("<slot> takes a name and bound attributes", prop.loc);
    }
    const site = { o: name, b: node.children.length ? this.block(node.children) : -1 };
    if (props.length) site.p = this.fn(`{${props.join(",")}}`);
    return { t: "$open", s: this.site(block, site) };
  }

  control(node, block) {
    const used = { tag: node.tag, attrs: [], events: [], loc: this.at(node.loc) };
    this.used.push(used);
    const ir = { t: node.tag, a: [], at: used.loc };
    // What a control takes as an element and a Rust component does not.
    const outer = (name, prop) => (used.outer ??= []).push([name, this.at(prop.loc)]);
    let named = "children";
    for (const prop of node.props) {
      const name = prop.type === 6 ? prop.name : prop.name === "bind" ? prop.arg?.content : null;
      if (name === "class" || name === "style") outer(name, prop);
      if (name === "class") {
        if (prop.type === 6) ir.k = prop.value.content.split(/\s+/).filter(Boolean);
        else ir.kd = this.slot(block, `_normalizeClass(${this.code(prop.exp)})`);
      } else if (name === "style") {
        if (prop.type !== 6) ir.yd = this.style(prop, used, block);
        else {
          ir.y = prop.value.content;
          this.inline.push(ir.y);
        }
      } else if (name === "key") {
        if (prop.type === 6) ir.key = prop.value.content;
      } else if (name === "ref") {
        this.fail("a template ref on a control is not supported", prop.loc);
      } else if (name) {
        const field = snake(name);
        used.attrs.push([field, this.at(prop.loc)]);
        ir.a.push([field, ...this.value(prop, block)]);
      } else if (prop.name === "on") {
        const event = snake(prop.arg.content);
        used.events.push([event, this.at(prop.loc)]);
        const [, handler, modifiers] = this.handler(prop, node);
        const at = block.h.push(handler) - 1;
        if (modifiers.length) block.m[at] = modifiers;
        const held = prop.modifiers.find(({ content }) => content !== "once");
        if (held) (used.held ??= []).push([held.content, this.at(prop.loc)]);
        (ir.o ??= []).push([event, at]);
      } else if (prop.name === "model") {
        if (prop.arg) this.fail("v-model takes no name here", prop.loc);
        used.model = this.at(prop.loc);
        const [, value, , update] = this.model(prop, node);
        ir.m = [this.slot(block, value), block.h.push(update) - 1];
      } else if (prop.name === "show") {
        outer("v-show", prop);
        ir.v = this.slot(block, `!!(${this.code(prop.exp)})`);
      } else if (prop.name === "slot") {
        named = this.slotName(prop);
      } else {
        this.fail(`v-${prop.name} is not supported`, prop.loc);
      }
    }
    const slots = node.children.filter((c) => c.type === 1 && c.tag === "template" && this.directive(c, "slot"));
    const children = node.children.filter(
      (c) => !slots.includes(c) && c.type !== 3 && !(c.type === 2 && !c.content.trim()),
    );
    const add = (name, content, loc) => {
      if (name === "children") {
        if (ir.c) this.fail(`<${node.tag}> has both #default and other children`, loc);
        used.children = true;
        ir.c = this.nodes(content, block);
        return;
      }
      if (ir.sl?.[name]) this.fail(`the slot ${name} is given twice`, loc);
      (used.slots ??= []).push([name, this.at(loc)]);
      (ir.sl ??= {})[name] = this.nodes(content, block);
    };
    // Text goes where the control's own text goes: which controls have one
    // is the control table's to say, so only layout containers wrap it.
    const layout = /^(Column|Row)$/.test(node.tag);
    if (children.length && named !== "children") {
      add(named, children, node.loc);
    } else if (children.length && !layout && children.every((c) => c.type === 2 || c.type === 5)) {
      used.text = true;
      ir.a.push(["$text", ...this.content(children, block)]);
    } else if (children.length) {
      add("children", children, node.loc);
    }
    for (const slot of slots) {
      add(this.slotName(this.directive(slot, "slot")), slot.children, slot.loc);
    }
    return ir;
  }

  /** The slot of a `:style`; what it holds goes to the build. */
  style(prop, used, block) {
    const exp = prop.exp ?? core.createSimpleExpression("style", false, prop.loc);
    this.computed.used = true;
    const written = exp.ast && styleObject(exp.ast);
    if (written) {
      used.style = written.map(([key, name, value]) => {
        this.computed.written.add(name);
        // Vue parses `(…)`: positions are one past.
        const start = core.advancePositionWithClone(exp.loc.start, exp.content, key.start - 1);
        return [name, this.at({ start }), value.type === "StringLiteral" && value.value.trim() ? value.value : null];
      });
    } else {
      this.computed.dynamic = true;
    }
    if (exp.ast) this.computed.walk(exp.ast);
    return this.slot(block, `_styleOf(${this.code(exp)})`);
  }

  /** The parameter of a Rust component `#name` fills. */
  slotName(prop) {
    if (prop.exp) this.fail("a slot of a Rust component passes nothing to the template", prop.loc);
    const name = prop.arg?.content ?? "default";
    return name === "default" ? "children" : snake(name);
  }

  js() {
    const fns = (list) => `[${list.join(",")}]`;
    const sites = this.blocks.map((block) =>
      block.s.map((site) => {
        const fields = Object.entries(site).map(([key, value]) => {
          if (key === "c" || key === "p") return `${key}:${value}`;
          if (key !== "on") return `${key}:${JSON.stringify(value)}`;
          return `on:{${Object.entries(value).map(([name, fn]) => `${JSON.stringify(name)}:${fn}`)}}`;
        });
        return `{${fields}}`;
      }),
    );
    const blocks = this.blocks.map(
      (block, at) =>
        `{e:${fns(block.e)},h:${fns(block.h)},s:${fns(sites[at])},f:${JSON.stringify(block.f)},` +
        `c:${JSON.stringify(block.c)},m:${JSON.stringify(block.m)},n:${JSON.stringify(block.n)}}`,
    );
    return `{blocks:[${blocks.join(",\n")}]}`;
  }
}

// ---- The bundle ----

const isRelative = (path) => /^[./]/.test(path) || /^[A-Za-z]:/.test(path);

async function build() {
  const templates = new Map();
  const manifest = { components: {} };
  const vendored = new Set();
  const computed = new Computed();

  const vue = {
    name: "nana-vue",
    setup(build) {
      build.onLoad({ filter: /\.vue$/ }, ({ path }) => {
        const id = relative(root, path).replaceAll("\\", "/");
        const source = readFileSync(path, "utf8");
        const { descriptor, errors } = sfc.parse(source, { filename: path, sourceMap: false });
        if (errors.length) throw new CompileError(`${id}: ${errors[0].message}`);
        const script = descriptor.scriptSetup ?? descriptor.script;
        if (script && !/^(ts|js)$/.test(script.lang ?? "js")) {
          throw new CompileError(`${id}: lang="${script.lang}" is for nana-ui-sfc, not this compiler`);
        }
        const compiled = script
          ? sfc.compileScript(descriptor, { id, inlineTemplate: false, isProd: !dev })
          : { content: "export default {}", bindings: {} };
        const template = new Template(
          id,
          descriptor.template?.content ?? "",
          descriptor.template?.loc.start ?? { line: 1, column: 1 },
          compiled.bindings ?? {},
          computed,
        );
        computed.template(descriptor.template?.content ?? "");
        for (const { content } of [descriptor.script, descriptor.scriptSetup].filter(Boolean)) computed.script(content);
        templates.set(id, template);
        const css = descriptor.styles.map((style) => style.content).join("\n");
        const named = `${descriptor.template?.content ?? ""}\n${script?.content ?? ""}`;
        const classes = [...new Set([...css.matchAll(/\.(-?[_a-zA-Z][\w-]*)/g)].map((m) => m[1]))];
        manifest.components[id] = {
          css,
          line: descriptor.styles[0]?.loc.start.line ?? 0,
          classes: classes.filter((name) => named.includes(name)),
          inline: [...new Set(template.inline)].sort(),
          controls: template.used,
        };
        const contents = [
          sfc.rewriteDefault(compiled.content, "__sfc", ["typescript"]),
          `__sfc.__nana = ${JSON.stringify(id)};`,
          "__sfc.render ??= () => null;",
          "export default __sfc;",
        ].join("\n");
        return { contents, loader: "ts", resolveDir: dirname(path) };
      });
      // The application's own modules, for what they give a `:style`.
      build.onLoad({ filter: /\.[jt]s$/, namespace: "file" }, ({ path }) => {
        if (!path.includes("node_modules") && !relative(root, path).startsWith("..")) {
          try {
            computed.script(readFileSync(path, "utf8"));
          } catch {
            // esbuild says it better.
          }
        }
        return undefined;
      });
    },
  };
  const shims = {
    name: "nana-shims",
    setup(build) {
      build.onResolve({ filter: /^vue$/ }, () => ({ path: join(here, "vue.js") }));
      build.onResolve({ filter: /^@nanaui\/script$/ }, () => ({ path: join(here, "host.js") }));
    },
  };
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
  const bundle = async (contents, plugins) => {
    const result = await esbuild.build({
      stdin: { contents, resolveDir: root, sourcefile: "nana-entry.js" },
      bundle: true,
      write: false,
      format: "iife",
      target: "es2022",
      legalComments: "none",
      charset: "utf8",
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
    return result.outputFiles[0].text;
  };

  const files = {};
  const start = `import ${JSON.stringify(entry)};`;
  if (dev) {
    files["scripts.js"] = await bundle(start, [vendor, vue]);
    const names = [...new Set(["vue", ...vendored])].sort();
    const lines = names.map((name, at) => `import * as m${at} from ${JSON.stringify(name)};`);
    const table = names.map((name, at) => `${JSON.stringify(name)}:{__esModule:true,...m${at}}`);
    const contents = `${lines.join("")}globalThis.__nana_vendor={${table}};`;
    files["vendor.js"] = await bundle(contents, [shims]);
  } else {
    files["scripts.js"] = await bundle(start, [shims, vue]);
  }

  const ids = [...templates.keys()].sort();
  const table = ids.map((id) => `${JSON.stringify(id)}:${templates.get(id).js()}`).join(",\n");
  const helpers = ["isRef", "unref", "renderList", "toDisplayString", "normalizeClass", "styleOf", "camelize", "toHandlerKey"];
  const alias = helpers.map((name) => `${name}:_${name}`).join(",");
  const code = `((h)=>{const {${alias}}=h;__nana.templates({${table}})})(__nana.helpers);`;
  const { code: js } = await esbuild.transform(code, {
    loader: "ts",
    charset: "utf8",
    target: "es2022",
    minify: !dev,
    treeShaking: false,
  });
  files["templates.js"] = js;
  manifest.components = Object.fromEntries(ids.map((id) => [id, manifest.components[id]]));
  Object.assign(manifest, computed.manifest());
  files["manifest.json"] = `${JSON.stringify(manifest, null, 1)}\n`;
  return files;
}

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
    if (!/\.(vue|ts|js)$/.test(file ?? "") || resolve(root, file).startsWith(out)) return;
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
