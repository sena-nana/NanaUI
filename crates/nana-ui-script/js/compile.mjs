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
import { mkdirSync, readFileSync, renameSync, watch, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { basename, dirname, join, relative, resolve } from "node:path";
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

const snake = (name) => name.replace(/[-:]/g, "_").replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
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

/** JS source inside a structure that is otherwise data. */
class Code {
  constructor(text) {
    this.text = text;
  }
}

const source = (value) => {
  if (value instanceof Code) return value.text;
  if (Array.isArray(value)) return `[${value.map(source).join(",")}]`;
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  const fields = Object.entries(value).filter(([, field]) => field !== undefined);
  return `{${fields.map(([name, field]) => `${JSON.stringify(name)}:${source(field)}`).join(",")}}`;
};

// What `<Virtual>` takes, as src/ir.rs reads it.
const WINDOW = ["row_height", "height", "width", "overscan", "measured", "grow"];

const isStatic = (arg) => !arg || (arg.type === 4 && arg.isStatic);

/**
 * One component's template. A block is what opens and closes together: the
 * template, a branch, a row, the content of a slot. It holds
 *
 *   e  expressions, one per slot        k  slots that are more than a value
 *   h  handlers                         m  what a handler asks for first
 *   s  sites: what can open in it       r  template refs
 *   n  the structure, for Rust
 */
class Template {
  constructor(id, source, start, scripts, computed) {
    this.computed = computed;
    this.id = id;
    this.start = start;
    this.scripts = scripts;
    this.blocks = [];
    this.ordinals = new Map();
    this.used = [];
    this.inline = [];
    this.locals = [];
    this.loops = 0;
    // Whether some element shows what its parent gives undeclared.
    this.rooted = source.includes("$attrs");
    // What components are given: their root element may be what takes it.
    this.given = { attrs: new Set(), events: new Set() };
    const parsed = core.baseParse(source, {
      prefixIdentifiers: true,
      isNativeTag: () => false,
      whitespace: "condense",
      expressionPlugins: ["typescript"],
      onError: (error) => this.fail(error.message, error.loc),
    });
    this.cx = core.createTransformContext(parsed, {
      prefixIdentifiers: true,
      bindingMetadata: scripts.bindings,
      expressionPlugins: ["typescript"],
      onError: (error) => this.fail(error.message, error.loc),
    });
    this.block(parsed.children, true);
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
    if (node.isStatic) return JSON.stringify(node.content);
    // The place, which the bundle makes a source map of.
    return `\0${this.at(node.loc)}\0${node.content}`;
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

  /** The value of a `v-bind`; `:name` alone is `:name="name"`. */
  bound(prop) {
    return this.code(prop.exp ?? core.createSimpleExpression(camelize(prop.arg.content), false, prop.loc));
  }

  params(node) {
    return core.processExpression(node, this.cx, true);
  }

  /** `body` as a function of its scope: `c` is the `args` of runtime.js. */
  fn(body) {
    const locals = this.locals.map((names, at) => `const [${names}]=$l[${at}].value;`).join("");
    const head = "(_ctx,_cache,$props,$setup,$data,$options,$l)=>";
    return new Code(locals ? `${head}{${locals}return (${body})}` : `${head}(${body})`);
  }

  // ---- Blocks ----

  /** Compile `nodes` as a block of its own; its index. */
  block(nodes, root = false) {
    const index = this.blocks.length;
    const block = { e: [], h: [], s: [], k: {}, m: {}, r: [] };
    this.blocks.push(block);
    block.n = this.nodes(nodes, block, root);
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

  /** A slot with the value of `body`, which `kind` (runtime.js) works on. */
  slot(block, body, ...kind) {
    const slot = block.e.push(body === null ? null : this.fn(body)) - 1;
    if (kind.length) block.k[slot] = kind;
    return slot;
  }

  site(block, fields) {
    return block.s.push(fields) - 1;
  }

  /**
   * `nodes` as elements, `v-if` chains and runs of text. `root`: they are
   * all a component shows, so a single one takes what the component was
   * given and does not declare.
   */
  nodes(nodes, block, root = false) {
    const units = this.units(nodes);
    root &&= units.length === 1;
    return units.map((unit) => {
      if (unit.text) {
        this.used.push({ tag: "Text", attrs: [], events: [], text: true, loc: this.at(unit.text[0].loc) });
        return { t: "Text", a: [["$text", ...this.content(unit.text, block)]] };
      }
      if (unit.tests) return this.chain(unit, block, root);
      return this.element(unit.node, block, root);
    });
  }

  units(nodes) {
    const units = [];
    const kept = nodes.filter((node) => node.type !== 3);
    for (let at = 0; at < kept.length; at++) {
      const node = kept[at];
      if (node.type === 2 || node.type === 5) {
        const run = [node];
        while (kept[at + 1]?.type === 2 || kept[at + 1]?.type === 5) run.push(kept[++at]);
        if (!run.every((part) => part.type === 2 && !part.content.trim())) units.push({ text: run });
        continue;
      }
      if (node.type !== 1) this.fail("unexpected node", node.loc);
      const test = this.directive(node, "if");
      if (!test) {
        const orphan = this.directive(node, "else") ?? this.directive(node, "else-if");
        if (orphan) this.fail(`v-${orphan.name} has no v-if before it`, orphan.loc);
        units.push({ node });
        continue;
      }
      const unit = { branches: [node], tests: [test] };
      units.push(unit);
      for (;;) {
        let next = at + 1;
        while (kept[next]?.type === 2 && !kept[next].content.trim()) next++;
        const other = kept[next]?.type === 1 && kept[next];
        const elseIf = other && this.directive(other, "else-if");
        if (!elseIf && !(other && this.directive(other, "else"))) break;
        unit.branches.push(other);
        unit.tests.push(elseIf || null);
        at = next;
        if (!elseIf) break;
      }
    }
    return units;
  }

  /** Which of `tests` holds first, from 1; 0 for none. */
  first(tests) {
    return tests.reduceRight(
      (rest, test, at) => (test ? `(${this.code(test.exp)})?${at + 1}:${rest}` : `${at + 1}`),
      "0",
    );
  }

  chain({ branches, tests }, block, root) {
    const slot = this.slot(block, this.first(tests), "branch");
    const sites = branches.map((branch) =>
      this.site(block, { b: this.block(this.unwrapped(branch), root), i: slot }),
    );
    return { t: "$if", v: slot, s: sites };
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
        (prop.type === 7 && prop.name === "bind" && isStatic(prop.arg) && prop.arg?.content === name),
    );
  }

  /** Take `prop` off `node`. */
  without(node, prop) {
    node.props = node.props.filter((other) => other !== prop);
    return prop;
  }

  /** A literal or slot, as the tail of an attribute's tuple. */
  value(prop, block) {
    if (prop.type === 6) return [prop.value?.content ?? true, -1];
    const { content = "" } = prop.exp ?? {};
    if (/^\s*(true|false|-?\d+(\.\d+)?|'[^'\\]*')\s*$/.test(content)) {
      return [JSON.parse(content.trim().replace(/^'|'$/g, '"')), -1];
    }
    return [null, this.slot(block, this.bound(prop))];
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

  // ---- What an element is given ----

  /**
   * An element's attributes and directives by what they are. `spreads`:
   * names come from an object or an expression, so the attributes are merged
   * at run time, in the order they are written.
   */
  read(node) {
    const read = { attrs: [], on: [], models: [], classes: [], styles: [], spreads: false };
    for (const prop of node.props) {
      const whole = prop.type === 7 && (!prop.arg || !isStatic(prop.arg));
      if (prop.type === 6) this.named(read, prop.name, prop);
      else if (prop.name === "bind") {
        const wrong = prop.modifiers.find(({ content }) => content !== "camel");
        if (wrong) this.fail(`.${wrong.content}: there is no DOM property or attribute to choose`, prop.loc);
        if (whole) {
          read.spreads = true;
          read.attrs.push([null, prop]);
          if (prop.exp.ast) this.computed.walk(prop.exp.ast);
        } else this.named(read, prop.arg.content, prop);
      } else if (prop.name === "on") {
        if (whole) {
          if (prop.modifiers.length) this.fail("modifiers need the event's name", prop.loc);
          read.spreads = true;
          read.attrs.push([null, prop]);
        } else read.on.push(prop);
      } else if (prop.name === "model") {
        if (!isStatic(prop.arg)) this.fail("v-model takes a name that is written out", prop.loc);
        read.models.push(prop);
      } else if (prop.name === "slot" || prop.name === "show" || prop.name === "text") {
        read[prop.name] = prop;
      } else if (prop.name === "html") {
        this.fail("v-html: there is no HTML here; `v-text` shows text", prop.loc);
        // Bindings are updated one by one, and nothing is shown before they
        // have their values.
      } else if (prop.name !== "memo" && prop.name !== "cloak") {
        this.fail(`v-${prop.name}: a directive works on a DOM element, and there is none`, prop.loc);
      }
    }
    if (read.spreads) this.computed.spread = true;
    return read;
  }

  named(read, name, prop) {
    if (name === "class") read.classes.push(prop);
    else if (name === "style") read.styles.push(prop);
    else if (name === "ref" || name === "key") read[name] = prop;
    else read.attrs.push([name, prop]);
  }

  /** `read.attrs` as objects to merge in order, and `last` after them. */
  parts({ attrs }, last = []) {
    const parts = [];
    let fields = [];
    const close = () => {
      if (fields.length) parts.push(`{${fields.join(",")}}`);
      fields = [];
    };
    for (const [name, prop] of attrs) {
      if (name !== null) {
        const value = prop.type === 6 ? JSON.stringify(prop.value?.content ?? "") : this.bound(prop);
        fields.push(`${JSON.stringify(name)}:${value}`);
      } else if (prop.arg) {
        const arg = this.code(prop.arg);
        const key = prop.name === "on" ? `_toHandlerKey(_camelize(${arg}||""))` : `${arg}||""`;
        const value = prop.name === "on" ? this.listener(prop) : this.code(prop.exp);
        fields.push(`[${key}]:${value}`);
      } else {
        close();
        parts.push(prop.name === "on" ? `_toHandlers(${this.code(prop.exp)})` : this.code(prop.exp));
      }
    }
    fields.push(...last);
    close();
    return parts;
  }

  /** The function a `v-on` with its name in brackets makes. */
  listener(prop) {
    const named = { ...prop, arg: core.createSimpleExpression("x", true, prop.loc) };
    const [{ value }] = core.transformOn(named, { props: [] }, this.cx).props;
    return this.text(value);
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

  /** The prop, its value, the event and the handler of a `v-model`. */
  model(prop, node) {
    prop.exp = this.expression(prop.exp);
    const [value, update] = core.transformModel(prop, node, this.cx).props;
    if (!value) this.fail("v-model needs a ref or a property", prop.loc);
    return [value.key.content, this.text(value.value), update.key.content, this.fn(this.text(update.value))];
  }

  ref(prop, block, component) {
    const name = prop.type === 6 ? JSON.stringify(prop.value.content) : this.code(prop.exp);
    return block.r.push({ n: this.fn(name), l: this.loops > 0 || undefined, c: component }) - 1;
  }

  classes(props) {
    const all = props.map((prop) => (prop.type === 6 ? JSON.stringify(prop.value.content) : this.bound(prop)));
    return `_normalizeClass(${all.length === 1 ? all[0] : `[${all}]`})`;
  }

  // ---- Elements ----

  element(node, block, root) {
    const loop = this.directive(node, "for");
    if (loop) return this.list(node, loop, block);
    if (node.tag === "template") this.fail("<template> needs v-if, v-for or v-slot", node.loc);
    const once = this.directive(node, "once");
    if (once) {
      this.without(node, once);
      return { t: "$open", s: this.site(block, { b: this.block([node], root), o: true }) };
    }
    const key = this.attribute(node, "key");
    // Another key is another element.
    if (key?.type === 7) return this.anew(this.bound(this.without(node, key)), node, block, root);
    if (node.tag === "slot") return this.outlet(node, block);
    if (node.tag === "Virtual") return this.virtual(node, block);
    if (node.tag === "component") return this.dynamic(node, block, root);
    const type = this.componentType(node.tag);
    return type ? this.component(node, type, block, root) : this.control(node, block, root);
  }

  /** `node` in a block that opens again whenever `identity` changes. */
  anew(identity, node, block, root) {
    const slot = this.slot(block, identity, "key");
    return { t: "$if", v: slot, s: [this.site(block, { b: this.block([node], root), i: slot })] };
  }

  virtual(node, block) {
    const rows = node.children.filter((child) => child.type === 1);
    const inner = rows.length === 1 && this.directive(rows[0], "for");
    if (!inner) this.fail("<Virtual> holds one element with v-for", node.loc);
    const { attrs, spreads, ...rest } = this.read(node);
    const other = spreads || Object.values(rest).some((part) => (Array.isArray(part) ? part.length : part));
    if (other) this.fail("<Virtual> takes attributes only", node.loc);
    for (const [name, prop] of attrs) {
      if (!WINDOW.includes(snake(name))) this.fail(`<Virtual> has no attribute ${name}`, prop.loc);
    }
    const window = attrs.map(([name, prop]) => [snake(name), this.value(prop, block)]);
    return { ...this.list(rows[0], inner, block), w: Object.fromEntries(window) };
  }

  list(node, loop, block) {
    this.without(node, loop);
    const { source, value, key, index } = loop.forParseResult;
    const from = this.code(source);
    const params = [value, key, index].map((param) => param && this.params(param));
    const names = params.map((param) => (param ? this.text(param) : "")).join(",");
    this.loops += 1;
    const made = this.within(params, names, () => {
      const holders = [node, ...(node.tag === "template" ? node.children : [])].filter((c) => c.type === 1);
      const holder = holders.find((c) => this.attribute(c, "key"));
      const keyed = holder && this.without(holder, this.attribute(holder, "key"));
      const by = keyed ? (keyed.type === 6 ? JSON.stringify(keyed.value.content) : this.bound(keyed)) : null;
      const outer = this.locals;
      this.locals = outer.slice(0, -1);
      const row = by === null ? "($a,$i)=>[$i,$a]" : `$a=>{const [${names}]=$a;return [${by},$a]}`;
      const slot = this.slot(block, `_renderList(${from},(...$a)=>$a).map(${row})`, "list");
      this.locals = outer;
      const body = node.tag === "template" ? node.children : [node];
      return { t: "$for", v: slot, s: this.site(block, { b: this.block(body), l: slot }) };
    });
    this.loops -= 1;
    return made;
  }

  // ---- Components ----

  /** The component a tag names, as an expression; `null` for a control. */
  componentType(tag) {
    const names = [tag, camelize(tag), pascal(tag)];
    const { bindings, registered, self } = this.scripts;
    const own = names.find((name) => bindings[name]?.startsWith("setup"));
    if (own) return `$setup[${JSON.stringify(own)}]`;
    const known = names.find((name) => registered.has(name) || name === self);
    return known ? `_component(_ctx.$,${JSON.stringify(known)})` : null;
  }

  /** `<component :is>`. */
  dynamic(node, block, root) {
    const is = this.attribute(node, "is");
    if (!is) this.fail("<component> needs :is with a component", node.loc);
    this.without(node, is);
    const literal = is.type === 6 ? is.value?.content : /^\s*'([^']*)'\s*$/.exec(is.exp?.content ?? "")?.[1];
    if (literal !== undefined) {
      const type = this.componentType(literal);
      // By name at run time, every control would have to be linked.
      if (!type) this.fail(`no component is named ${literal}; a control is written as its tag`, is.loc);
      return this.component(node, type, block, root);
    }
    const type = `_component(_ctx.$,${this.bound(is)})`;
    const slot = this.slot(block, type, "is");
    const inner = { e: [], h: [], s: [], k: {}, m: {}, r: [] };
    const at = this.blocks.push(inner) - 1;
    inner.n = [this.component(node, type, inner, root)];
    return { t: "$if", v: slot, s: [this.site(block, { b: at, i: slot })] };
  }

  component(node, type, block, root) {
    const read = this.read(node);
    if (read.text) this.fail("v-text is not supported on a component", read.text.loc);
    const on = read.on.map((prop) => {
      this.given.events.add(snake(prop.arg.content));
      const [name, handler, modifiers] = this.handler(prop, node);
      const once = modifiers.includes("once");
      const held = modifiers.filter((modifier) => modifier !== "once");
      // Vue's own `emit` knows the name.
      return [once ? `${name}Once` : name, handler, ...(held.length ? [held] : [])];
    });
    const last = [];
    for (const prop of read.models) {
      const [name, value, event, update] = this.model(prop, node);
      last.push(`${JSON.stringify(name)}:${value}`);
      on.push([event, update]);
      if (prop.modifiers.length) {
        const flags = prop.modifiers.map(({ content }) => `${JSON.stringify(content)}:true`);
        last.push(`${JSON.stringify(name === "modelValue" ? "modelModifiers" : `${name}Modifiers`)}:{${flags}}`);
      }
    }
    if (read.classes.length) last.push(`"class":${this.classes(read.classes)}`);
    if (read.styles.length) last.push(`"style":[${read.styles.map((prop) => this.styled(prop))}]`);
    for (const [name] of read.attrs) if (name !== null) this.given.attrs.add(snake(name));
    const ordinal = this.ordinals.get(node.tag) ?? 0;
    this.ordinals.set(node.tag, ordinal + 1);
    if (root) this.rooted = true;
    const parts = this.parts(read, last);
    const slots = this.contents(node, read.slot, block);
    const site = {
      c: this.fn(type),
      n: `${node.tag}#${ordinal}`,
      p: parts.length ? this.fn(`[${parts}]`) : undefined,
      // Its names may change.
      x: read.spreads || undefined,
      on,
      v: read.show && this.fn(`!!(${this.code(read.show.exp)})`),
      f: read.ref && this.ref(read.ref, block, true),
      g: root || undefined,
      sl: slots,
      d: slots.some((slot) => slot.n instanceof Code || slot.i || slot.l) || undefined,
    };
    return { t: "$open", s: this.site(block, site) };
  }

  /** The children of an element that are not in a `<template #name>`. */
  rest(node, slots) {
    const rest = node.children.filter((c) => !slots.includes(c) && c.type !== 3);
    // White space between two texts counts, but alone it is nothing.
    return rest.every((c) => c.type === 2 && !c.content.trim()) ? [] : rest;
  }

  slotted(node) {
    return node.children.filter((c) => c.type === 1 && c.tag === "template" && this.directive(c, "slot"));
  }

  /** What `node` puts into the slots of a component. */
  contents(node, direct, block) {
    const slots = this.slotted(node);
    const rest = this.rest(node, slots);
    const out = [];
    const content = (at, children, extra = {}) => {
      const name = isStatic(at?.arg) ? (at?.arg?.content ?? "default") : this.fn(this.code(at.arg));
      if (typeof name === "string" && !extra.i && out.some((slot) => slot.n === name && !slot.i)) {
        this.fail(`the slot ${name} is given twice`, (at ?? node).loc);
      }
      const param = at?.exp && this.params(at.exp);
      const inner = this.within([param], param ? this.text(param) : "", () => this.block(children));
      out.push({ n: name, b: inner, ...extra });
    };
    let tests = [];
    for (const slot of slots) {
      const at = this.directive(slot, "slot");
      const [test, other, loop] = ["if", "else-if", "for"].map((name) => this.directive(slot, name));
      const last = this.directive(slot, "else");
      if (test) tests = [test];
      else if (other || last) {
        if (!tests.length) this.fail(`v-${(other ?? last).name} has no v-if before it`, (other ?? last).loc);
        tests = [...tests, other ?? null];
      } else tests = [];
      const condition = tests.length ? { i: this.fn(`(${this.first(tests)})===${tests.length}`) } : {};
      if (last) tests = [];
      if (!loop) {
        content(at, slot.children, condition);
        continue;
      }
      if (tests.length) this.fail("v-if and v-for on one slot: put one of them on an element", loop.loc);
      const { source, value, key, index } = loop.forParseResult;
      const from = this.fn(`_renderList(${this.code(source)},(...$a)=>$a)`);
      const params = [value, key, index].map((param) => param && this.params(param));
      const names = params.map((param) => (param ? this.text(param) : "")).join(",");
      this.loops += 1;
      this.within(params, names, () => content(at, slot.children, { l: from }));
      this.loops -= 1;
    }
    if (rest.length) content(direct, rest);
    return out;
  }

  /** `<slot>`. */
  outlet(node, block) {
    const name = this.attribute(node, "name");
    if (name) this.without(node, name);
    const read = this.read(node);
    const wrong = [...read.on, ...read.models, ...read.classes, ...read.styles, read.ref, read.show].find(Boolean);
    if (wrong) this.fail("<slot> takes a name and attributes", wrong.loc);
    // As the content names them.
    read.attrs = read.attrs.map(([own, prop]) => [own && camelize(own), prop]);
    const parts = this.parts(read);
    const named = !name ? '"default"' : name.type === 6 ? JSON.stringify(name.value.content) : this.bound(name);
    const slot = this.slot(block, named, "outlet", name?.type === 7, node.children.length > 0);
    const site = {
      i: slot,
      b: node.children.length ? this.block(node.children) : undefined,
      p: parts.length ? this.fn(`[${parts}]`) : undefined,
    };
    return { t: "$if", v: slot, s: [this.site(block, site)] };
  }

  // ---- Controls ----

  control(node, block, root) {
    const read = this.read(node);
    const used = { tag: node.tag, attrs: [], events: [], loc: this.at(node.loc) };
    this.used.push(used);
    const ir = { t: node.tag, a: [], at: used.loc };
    // What a control takes as an element and a Rust component does not.
    const outer = (name, prop) => (used.outer ??= []).push([name, this.at(prop.loc)]);
    for (const [name, prop] of read.attrs) {
      if (name === null) continue;
      used.attrs.push([snake(name), this.at(prop.loc)]);
      if (!read.spreads) ir.a.push([snake(name), ...this.value(prop, block)]);
    }
    this.look(read, ir, used, block, outer);
    if (read.key) ir.key = read.key.value.content;
    if (read.ref) {
      outer("ref", read.ref);
      ir.r = this.ref(read.ref, block);
    }
    for (const prop of read.on) {
      const event = snake(prop.arg.content);
      used.events.push([event, this.at(prop.loc)]);
      const [, handler, modifiers] = this.handler(prop, node);
      const at = block.h.push(handler) - 1;
      if (modifiers.length) block.m[at] = modifiers;
      const held = prop.modifiers.find(({ content }) => content !== "once");
      if (held) (used.held ??= []).push([held.content, this.at(prop.loc)]);
      (ir.o ??= []).push([event, at]);
    }
    if (read.models.length) ir.m = this.edited(read.models, node, used, block);
    if (read.spreads || root) {
      used.open = true;
      this.rooted ||= root;
      ir.w = this.slot(block, read.spreads ? `[${this.parts(read)}]` : null, "spread", root);
    }
    this.inside(node, read, ir, used, block);
    return ir;
  }

  /** `class`, `style` and `v-show`. */
  look({ classes, styles, show }, ir, used, block, outer) {
    for (const prop of classes) outer("class", prop);
    for (const prop of styles) outer("style", prop);
    const [written, bound] = [classes.filter((p) => p.type === 6), classes.filter((p) => p.type === 7)];
    if (written.length) ir.k = written.flatMap((prop) => prop.value.content.split(/\s+/).filter(Boolean));
    if (bound.length) ir.kd = this.slot(block, this.classes(bound));
    for (const prop of styles) {
      if (prop.type === 7) ir.yd = this.slot(block, `_styleOf(${this.styled(prop, used)})`);
      else {
        ir.y = prop.value.content;
        this.inline.push(ir.y);
      }
    }
    if (show) {
      outer("v-show", show);
      ir.v = this.slot(block, `!!(${this.code(show.exp)})`);
    }
  }

  /** `v-model`'s slot and handler. */
  edited([prop, second], node, used, block) {
    if (second || prop.arg) this.fail("a control has one v-model, without a name", (second ?? prop).loc);
    const casts = prop.modifiers.map(({ content }) => content);
    const wrong = casts.find((name) => name !== "trim" && name !== "number");
    if (wrong === "lazy") this.fail(".lazy: use :value with the control's @submit or @change", prop.loc);
    if (wrong) this.fail(`.${wrong}: a control knows .trim and .number`, prop.loc);
    used.model = this.at(prop.loc);
    const [, value, , update] = this.model(prop, node);
    const handler = block.h.push(update) - 1;
    const slot = casts.length ? this.slot(block, value, "typed") : this.slot(block, value);
    if (casts.length) block.m[handler] = { casts, slot };
    return [slot, handler];
  }

  /** Children, slots of a Rust component and text. */
  inside(node, read, ir, used, block) {
    const slots = this.slotted(node);
    const children = this.rest(node, slots);
    const named = read.slot ? this.slotName(read.slot) : "children";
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
    if (read.text) {
      if (children.length) this.fail("v-text and content", read.text.loc);
      used.text = true;
      ir.a.push(["$text", null, this.slot(block, `_toDisplayString(${this.code(read.text.exp)})`)]);
    } else if (children.length && named !== "children") {
      add(named, children, node.loc);
    } else if (children.length && !layout && children.every((c) => c.type === 2 || c.type === 5)) {
      used.text = true;
      ir.a.push(["$text", ...this.content(children, block)]);
    } else if (children.length) {
      add("children", children, node.loc);
    }
    for (const slot of slots) {
      const fixed = ["if", "else", "else-if", "for"].map((name) => this.directive(slot, name)).find(Boolean);
      if (fixed) this.fail("a slot of a Rust component is always given: put the condition inside", fixed.loc);
      add(this.slotName(this.directive(slot, "slot")), slot.children, slot.loc);
    }
  }

  /** The code of a style; what it holds goes to the build. */
  styled(prop, used) {
    this.computed.used = true;
    if (prop.type === 6) {
      this.computed.dynamic = true;
      this.computed.text(prop.value.content);
      return JSON.stringify(prop.value.content);
    }
    const exp = prop.exp ?? core.createSimpleExpression("style", false, prop.loc);
    const written = exp.ast && styleObject(exp.ast);
    if (!written) this.computed.dynamic = true;
    else if (used) {
      used.style = written.map(([key, name, value]) => {
        // Vue parses `(…)`: positions are one past.
        const start = core.advancePositionWithClone(exp.loc.start, exp.content, key.start - 1);
        return [name, this.at({ start }), value.type === "StringLiteral" && value.value.trim() ? value.value : null];
      });
    }
    for (const [, name] of written ?? []) this.computed.written.add(name);
    if (exp.ast) this.computed.walk(exp.ast);
    return this.code(exp);
  }

  /** The parameter of a Rust component `#name` fills. */
  slotName(prop) {
    if (!isStatic(prop.arg)) this.fail("a slot of a Rust component has its name written out", prop.loc);
    if (prop.exp) this.fail("a slot of a Rust component passes nothing to the template", prop.loc);
    const name = prop.arg?.content ?? "default";
    return name === "default" ? "children" : snake(name);
  }

  js() {
    return source({ r: this.rooted || undefined, blocks: this.blocks });
  }
}

// ---- The bundle ----

const isRelative = (path) => /^[./]/.test(path) || /^[A-Za-z]:/.test(path);

// A browser's globals the engine lacks, by the module of js/web that has them.
const WEB = {
  abort: ["AbortController", "AbortSignal"],
  clone: ["structuredClone"],
  encoding: ["TextDecoder", "TextEncoder"],
  events: ["Event", "EventTarget"],
  fetch: ["fetch", "Headers", "Request", "Response"],
  url: ["URL", "URLSearchParams"],
};

/** The globals `code` may use: whatever way it does, their names are in it. */
function webIn(code) {
  // Object URLs are a page's, and Pinia's devtools speak of them.
  const text = code.replace(/\bURL\.(create|revoke)ObjectURL\b/g, "");
  return Object.values(WEB)
    .flat()
    .filter((name) => new RegExp(`(?<![\\w$])${name}(?![\\w$])`).test(text));
}

/** A module that defines `names`, before the application's run. */
function webModule(names) {
  const imports = Object.entries(WEB).map(([file, has]) => {
    const used = has.filter((name) => names.includes(name));
    return used.length ? `import { ${used} } from ${JSON.stringify(`./web/${file}.js`)};\n` : "";
  });
  return `${imports.join("")}Object.assign(globalThis, { ${names} });`;
}

const inline = (map) => `\n//# sourceMappingURL=data:application/json;base64,${Buffer.from(JSON.stringify(map)).toString("base64")}`;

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
function unmark(code) {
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

/** A `.vue` file, its script compiled. */
function component(path) {
  const id = relative(root, path).replaceAll("\\", "/");
  const { descriptor, errors } = sfc.parse(readFileSync(path, "utf8"), { filename: path });
  if (errors.length) throw new CompileError(`${id}: ${errors[0].message}`);
  const script = descriptor.scriptSetup ?? descriptor.script;
  if (script && !/^(ts|js)$/.test(script.lang ?? "js")) {
    throw new CompileError(`${id}: lang="${script.lang}" is for nana-ui-sfc, not this compiler`);
  }
  if (descriptor.cssVars.length) {
    throw new CompileError(`${id}: v-bind(${descriptor.cssVars[0]}) in <style>: a stylesheet is compiled; use :style`);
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
  return { id, template, styles, scripts, compiled };
}

const classesIn = (css) => [...new Set([...css.matchAll(/\.(-?[_a-zA-Z][\w-]*)/g)].map((m) => m[1]))];

/** The module of a `.vue` file. */
function moduleOf({ id, styles, compiled }) {
  // A class keeps its name: it is its component's own anyway.
  const modules = styles
    .filter((style) => style.module)
    .map(({ module, content }) => [
      module === true ? "$style" : module,
      Object.fromEntries(classesIn(content).map((name) => [name, name])),
    ]);
  const lines = [compiled.content, `__sfc.__nana = ${JSON.stringify(id)};`, "__sfc.render ??= () => null;"];
  if (modules.length) lines.push(`__sfc.__cssModules = ${JSON.stringify(Object.fromEntries(modules))};`);
  return `${lines.join("\n")}\nexport default __sfc;${compiled.map ? inline(compiled.map) : ""}`;
}

/** A component's part of the manifest. */
function looks({ styles, template, scripts }, { inline, used }) {
  const css = styles.map(({ content }) => content).join("\n");
  const named = [template?.content ?? "", ...scripts].join("\n");
  return {
    css,
    line: styles[0]?.line ?? 0,
    classes: classesIn(css).filter((name) => named.includes(name)),
    inline: [...new Set(inline)].sort(),
    controls: used,
  };
}

/**
 * What an element marked `open` may be given besides its own attributes:
 * whatever some component is given, and with objects or names from scripts,
 * every name there is in them. No control is linked for it; those in use have
 * a few more attributes.
 */
function givenBy(templates, computed) {
  const all = (kind) => templates.flatMap(({ given }) => [...given[kind]]);
  const [attrs, events] = [new Set(all("attrs")), new Set(all("events"))];
  if (computed.spread) {
    for (const name of [...computed.keys, ...computed.words]) {
      if (!/^[a-z][\w-]*$/i.test(name)) continue;
      const event = /^on-?([A-Za-z].*)$/.exec(name);
      if (event) events.add(snake(event[1][0].toLowerCase() + event[1].slice(1)));
      attrs.add(snake(name));
      // `@[name]` and the keys of `v-on="{ … }"`.
      events.add(snake(name));
    }
  }
  return { attrs: [...attrs].sort(), events: [...events].sort() };
}

async function build() {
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
      build.onLoad({ filter: /./, namespace: "nana-web" }, () => ({ contents: webModule(web), resolveDir: here }));
      build.onResolve({ filter: /^vue$/ }, () => ({ path: join(here, "vue.js") }));
      build.onResolve({ filter: /^@nanaui\/script$/ }, () => ({ path: join(here, "host.js") }));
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
    const { template, compiled, local } = components.get(id);
    const { content, start, id: from } = template ?? { content: "", start: { line: 1, column: 1 }, id };
    computed.template(content);
    const names = new Set([...registered, ...local]);
    const self = pascal(basename(id, ".vue"));
    return new Template(from, content, start, { bindings: compiled.bindings ?? {}, registered: names, self }, computed);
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
    charset: "utf8",
    target: "es2022",
    minify: !dev,
    treeShaking: false,
  });
  files["templates.js"] = js;
  files["templates.js.map"] = map;
  const manifest = {
    components: Object.fromEntries(ids.map((id, at) => [id, looks(components.get(id), templates[at])])),
    given: givenBy(templates, computed),
    ...computed.manifest(),
  };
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
