// A component's template: its expressions as functions, its structure as data.
import { core, sfc } from "./app.mjs";
import { BUILTIN, declared } from "./builtin.mjs";
import { bareNode, classNames, literal, styleObject } from "./expressions.mjs";
import { CompileError, camelize, hyphenate, pascal, snake, words } from "./names.mjs";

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

// The transitions that need no classes: how far they come from (x, y) and how
// large, faded out.
const MOTIONS = {
  fade: [0, 0, 1],
  "slide-up": [0, 12, 1],
  "slide-down": [0, -12, 1],
  "slide-left": [12, 0, 1],
  "slide-right": [-12, 0, 1],
  scale: [0, 0, 0.95],
};

const isStatic = (arg) => !arg || (arg.type === 4 && arg.isStatic);

/**
 * One component's template. A block is what opens and closes together: the
 * template, a branch, a row, the content of a slot. It holds
 *
 *   e  expressions, one per slot        k  slots that are more than a value
 *   h  handlers                         m  what a handler asks for first
 *   s  sites: what can open in it       r  template refs
 *   c  include and exclude of <KeepAlive>, by slot
 *   o  the name of a <slot>, by slot, where it is written out
 *   f  the <slot> that is all there is in the content of another
 *   n  the structure, for Rust
 */
export class Template {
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
    // Names of transitions, whose classes no template writes out.
    this.motions = new Set();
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

  /** `body` as a function of its scope: `c` is the `args` of scopes.js. */
  fn(body) {
    const locals = this.locals.map((names, at) => `const [${names}]=$l[${at}].value;`).join("");
    const head = "(_ctx,_cache,$props,$setup,$data,$options,$l)=>";
    return new Code(locals ? `${head}{${locals}return (${body})}` : `${head}(${body})`);
  }

  // ---- Blocks ----

  /** Compile `nodes` as a block of its own; its index. */
  block(nodes, root = false) {
    const index = this.reserve();
    const block = this.blocks[index];
    block.n = this.nodes(nodes, block, root);
    return index;
  }

  reserve() {
    return this.blocks.push({ e: [], h: [], s: [], k: {}, m: {}, r: [] }) - 1;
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
      this.site(block, { b: this.branch(branch, root), i: slot }),
    );
    return { t: "$if", v: slot, s: sites };
  }

  /** The block of a branch: a `<template>`'s children, or the element. */
  branch(node, root) {
    node.props = node.props.filter((p) => !(p.type === 7 && /^(if|else|else-if)$/.test(p.name)));
    if (node.tag !== "template" || this.directive(node, "for")) return this.block([node], root);
    const key = this.attribute(node, "key");
    if (key?.type !== 7) return this.block(node.children, root);
    const index = this.reserve();
    const block = this.blocks[index];
    block.n = [this.anew(this.bound(key), node.children, block, root)];
    return index;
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
    const written = literal(prop.exp?.ast);
    if (written !== undefined && typeof written !== "object") return [written, -1];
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

  /** What the text of `props` can have: `true` when it is always the same. */
  classNames(props) {
    if (props.every((prop) => prop.type === 6)) return true;
    const names = props.map((prop) => {
      if (prop.type === 6) return words(prop.value.content);
      return prop.exp?.ast ? classNames(prop.exp.ast) : null;
    });
    return names.includes(null) ? null : names.flat();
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
    if (key?.type === 7) return this.anew(this.bound(this.without(node, key)), [node], block, root);
    if (node.tag === "slot") return this.outlet(node, block);
    if (node.tag === "Virtual") return this.virtual(node, block);
    if (node.tag === "component") return this.dynamic(node, block, root);
    if (this.isOurs(node.tag, "Transition")) return this.transition(node, block, root);
    if (this.isOurs(node.tag, "TransitionGroup")) return this.group(node, block, root);
    if (this.isOurs(node.tag, "KeepAlive")) return this.keepAlive(node, block, root);
    const type = this.componentType(node.tag);
    return type ? this.component(node, type, block, root) : this.control(node, block, root);
  }

  /** Whether `tag` is Vue's own `name` and no component of the application. */
  isOurs(tag, name) {
    return pascal(tag) === name && !this.scripts.own(name);
  }

  /** The one `$if` or `$for` in `node`, which says what it does with it. */
  only(node, block, root, wanted) {
    const made = this.nodes(node.children, block, root);
    const [one] = made;
    const kind = one && block.k[one.v]?.[0];
    if (made.length !== 1 || !wanted.includes(kind) || one.w) {
      const shown = node.children.find((c) => c.type === 1 && this.directive(c, "show"));
      const why = shown
        ? "v-show stays in place without an animation: use v-if"
        : wanted.includes("list")
          ? "it holds one element with v-for"
          : "it holds one element with v-if or :key, or a <component :is>";
      this.fail(`<${node.tag}>: ${why}`, node.loc);
    }
    return one;
  }

  /** A number, or an object of numbers with these `names`, that is written out. */
  constant(prop, names = []) {
    const text = prop.type === 6 ? prop.value?.content : prop.exp?.content;
    const value = prop.type === 6 ? Number(text) : literal(prop.exp?.ast);
    if (Number.isFinite(value)) return value;
    if (names.length && value && typeof value === "object") {
      const wrong = Object.entries(value).find(([name, one]) => !names.includes(name) || !Number.isFinite(one));
      if (wrong) this.fail(`${wrong[0]}: it takes a number, or numbers for ${names.join(" and ")}`, prop.loc);
      return value;
    }
    return this.fail(`${text}: it is read when the page is built: write the number out`, prop.loc);
  }

  /** The name and times of a `<Transition>`, with the props that are not. */
  motion(node) {
    const read = this.read(node);
    const wrong = [...read.on, ...read.models, read.ref, read.show, read.slot, read.text].find(Boolean);
    if (wrong) this.fail(`<${node.tag}> tells nothing and takes no more than name, duration and move`, wrong.loc);
    const motion = { at: this.at(node.loc) };
    let name;
    const others = [];
    for (const [own, prop] of read.attrs) {
      if (own === "name") {
        name = prop.type === 6 ? prop.value.content : literal(prop.exp?.ast);
        if (typeof name !== "string") this.fail("the name of a transition is written out", prop.loc);
      } else if (own === "duration") {
        const time = this.constant(prop, ["enter", "leave"]);
        [motion.enter, motion.leave] = typeof time === "number" ? [time, time] : [time.enter, time.leave];
      } else if (own === "move") motion.move = this.constant(prop);
      else others.push(prop);
    }
    const { classes } = this.scripts;
    const styled = (one) => classes.some((c) => c === `${one}-enter-from` || c === `${one}-leave-to`);
    motion.n = name ?? (styled("v") ? "v" : "fade");
    if (!styled(motion.n)) motion.from = Object.hasOwn(MOTIONS, motion.n) ? MOTIONS[motion.n] : undefined;
    if (!styled(motion.n) && !motion.from) {
      const known = Object.keys(MOTIONS).join(", ");
      this.fail(`no transition is named ${motion.n}: give it .${motion.n}-enter-from and .${motion.n}-enter-active, or use one of ${known}`, node.loc);
    }
    this.motions.add(motion.n);
    return [motion, [...others, ...read.classes, ...read.styles]];
  }

  transition(node, block, root) {
    const [motion, [other]] = this.motion(node);
    if (other) {
      const { rawName, name } = other;
      const what = `<Transition> has no ${rawName ?? name}`;
      this.fail(name === "mode" ? `${what}: the old one leaves in its place while the new one enters` : what, other.loc);
    }
    return Object.assign(this.only(node, block, root, ["branch", "key", "is"]), { tr: motion });
  }

  group(node, block, root) {
    const row = node.children.find((child) => child.type === 1 && this.directive(child, "for"));
    // By its place, the last row would leave for whichever goes.
    if (row && !this.keyHolder(row)) this.fail(`<${node.tag}>: its rows need a :key`, row.loc);
    const tag = this.attribute(node, "tag");
    const [motion, others] = this.motion({ ...node, props: node.props.filter((prop) => prop !== tag) });
    if (!tag) {
      if (others.length) this.fail("without a `tag` there is no element for it", others[0].loc);
      return Object.assign(this.only(node, block, root, ["list"]), { tr: motion });
    }
    if (tag.type !== 6) this.fail("the tag of a <TransitionGroup> is written out", tag.loc);
    // The element, with the list in it.
    const made = this.element({ ...node, tag: tag.value.content, props: others }, block, root);
    const [one] = made.c ?? [];
    if (made.c?.length !== 1 || block.k[one.v]?.[0] !== "list" || one.w) {
      this.fail("<TransitionGroup>: it holds one element with v-for", node.loc);
    }
    one.tr = motion;
    return made;
  }

  keepAlive(node, block, root) {
    const { attrs, spreads, ...rest } = this.read(node);
    const wrong = attrs.find(([name]) => !["include", "exclude", "max"].includes(name));
    const other = Object.values(rest).some((part) => (Array.isArray(part) ? part.length : part));
    if (spreads || wrong || other) this.fail("<KeepAlive> takes include, exclude and max", node.loc);
    const given = Object.fromEntries(attrs);
    const one = this.only(node, block, root, ["branch", "key", "is"]);
    // Those that wait; the one shown counts for Vue.
    one.keep = given.max ? Math.max(0, this.constant(given.max) - 1) : 1e9;
    const rule = ["include", "exclude"].map((name) => {
      const prop = given[name];
      if (!prop) return "null";
      return prop.type === 6 ? JSON.stringify(prop.value.content) : this.bound(prop);
    });
    (block.c ??= {})[one.v] = this.fn(`[${rule}]`);
    return one;
  }

  /** `nodes` in a block that opens again whenever `identity` changes. */
  anew(identity, nodes, block, root) {
    const slot = this.slot(block, identity, "key");
    return { t: "$if", v: slot, s: [this.site(block, { b: this.block(nodes, root), i: slot })] };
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

  /** What of a `v-for` has the `:key` of its rows. */
  keyHolder(node) {
    const holders = [node, ...(node.tag === "template" ? node.children : [])].filter((c) => c.type === 1);
    return holders.find((c) => this.attribute(c, "key"));
  }

  list(node, loop, block) {
    this.without(node, loop);
    const { source, value, key, index } = loop.forParseResult;
    const from = this.code(source);
    const params = [value, key, index].map((param) => param && this.params(param));
    const names = params.map((param) => (param ? this.text(param) : "")).join(",");
    this.loops += 1;
    const made = this.within(params, names, () => {
      const holder = this.keyHolder(node);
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
    const { registered, self } = this.scripts;
    const own = names.find((name) => this.scripts.own(name));
    if (own) return `$setup[${JSON.stringify(own)}]`;
    const known = names.find((name) => registered.has(name) || name === self);
    return known ? `_component(_ctx.$,${JSON.stringify(known)})` : null;
  }

  /** `<component :is>`. */
  dynamic(node, block, root) {
    const is = this.attribute(node, "is");
    if (!is) this.fail("<component> needs :is with a component", node.loc);
    this.without(node, is);
    const name = is.type === 6 ? is.value?.content : literal(is.exp?.ast);
    if (typeof name === "string") {
      const type = this.componentType(name);
      // By name at run time, every control would have to be linked.
      if (!type) this.fail(`no component is named ${name}; a control is written as its tag`, is.loc);
      return this.component(node, type, block, root);
    }
    const type = `_component(_ctx.$,${this.bound(is)})`;
    const slot = this.slot(block, type, "is");
    const at = this.reserve();
    const inner = this.blocks[at];
    inner.n = [this.component(node, type, inner, root)];
    return { t: "$if", v: slot, s: [this.site(block, { b: at, i: slot })] };
  }

  component(node, type, block, root) {
    const read = this.read(node);
    if (read.text) this.fail("v-text is not supported on a component", read.text.loc);
    const builtin = BUILTIN.find((name) => this.isOurs(node.tag, name));
    if (builtin) this.known(builtin, node, read);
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
    // An object may have a class of its own beside it.
    const names = read.classes.length && !read.spreads ? this.classNames(read.classes) : null;
    if (read.spreads) this.computed.passed = true;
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
      k: names ?? undefined,
      sl: slots,
      d: slots.some((slot) => slot.n instanceof Code || slot.i || slot.l) || undefined,
    };
    return { t: "$open", s: this.site(block, site) };
  }

  /** Check what `<name>`, a component of this compiler, is given. */
  known(name, node, read) {
    const { props, emits, slots } = declared(name);
    const list = (all) => (all.length ? all.join(", ") : "none");
    for (const prop of [...read.classes, ...read.styles, ...read.models, read.show].filter(Boolean)) {
      this.fail(`<${name}> has no element for it`, prop.loc);
    }
    for (const [own, prop] of read.attrs) {
      if (own !== null && !props.has(camelize(own))) {
        this.fail(`<${name}> has no ${own}; attributes: ${list([...props.keys()])}`, prop.loc);
      }
    }
    for (const prop of read.on) {
      const event = prop.arg.content;
      if (!emits.includes(camelize(event))) this.fail(`<${name}> has no @${event}; events: ${list(emits)}`, prop.loc);
    }
    for (const child of this.slotted(node)) {
      const slot = this.directive(child, "slot");
      const own = slot.arg?.content ?? "default";
      if (isStatic(slot.arg) && !slots.includes(own)) {
        this.fail(`<${name}> has no #${own}; slots: ${list(slots)}`, slot.loc);
      }
    }
    if (read.spreads) return;
    for (const [own, required] of props) {
      if (required && !read.attrs.some(([one]) => one !== null && camelize(one) === own)) {
        this.fail(`<${name}> needs ${own}`, node.loc);
      }
    }
    const to = name === "Teleport" && read.attrs.find(([own, prop]) => own === "to" && prop.type === 6)?.[1];
    if (to && to.value?.content !== "body") {
      this.fail(`<Teleport> goes to "body" or to the template ref of an element: there are no selectors`, to.loc);
    }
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
      // A lone <slot> without content of its own.
      const { n: made, k: kinds, o: names } = this.blocks[inner];
      if (made.length === 1 && names?.[made[0].v] && !kinds[made[0].v][2]) this.blocks[inner].f = names[made[0].v];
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
    const own = node.children.length > 0;
    const slot = this.slot(block, named, "outlet", name?.type === 7, own);
    if (name?.type !== 7) (block.o ??= {})[slot] = name?.value.content ?? "default";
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
      used.open = read.spreads ? "object" : "parent";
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
    if (bound.length) {
      ir.kd = this.slot(block, this.classes(bound));
      ir.kn = this.classNames(bound) ?? undefined;
    }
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
    const add = (name, content, loc, at) => {
      const made = () => {
        if (!at?.exp) return this.nodes(content, block);
        // The component fills it, each time with other properties.
        (used.scoped ??= []).push([name, this.at(loc)]);
        const param = this.params(at.exp);
        const inner = this.within([param], this.text(param), () => this.block(content));
        return [{ t: "$open", s: this.site(block, { b: inner, a: true }) }];
      };
      if (name === "children") {
        if (ir.c) this.fail(`<${node.tag}> has both #default and other children`, loc);
        used.children = true;
        ir.c = made();
        return;
      }
      if (ir.sl?.[name]) this.fail(`the slot ${name} is given twice`, loc);
      (used.slots ??= []).push([name, this.at(loc)]);
      (ir.sl ??= {})[name] = made();
    };
    // Text goes where the control's own text goes: which controls have one
    // is the control table's to say, so only layout containers wrap it.
    const layout = /^(Column|Row)$/.test(node.tag);
    if (read.text) {
      if (children.length) this.fail("v-text and content", read.text.loc);
      used.text = true;
      ir.a.push(["$text", null, this.slot(block, `_toDisplayString(${this.code(read.text.exp)})`)]);
    } else if (children.length && (named !== "children" || read.slot?.exp)) {
      add(named, children, node.loc, read.slot);
    } else if (children.length && !layout && children.every((c) => c.type === 2 || c.type === 5)) {
      used.text = true;
      ir.a.push(["$text", ...this.content(children, block)]);
    } else if (children.length) {
      add("children", children, node.loc);
    }
    for (const slot of slots) {
      const fixed = ["if", "else", "else-if", "for"].map((name) => this.directive(slot, name)).find(Boolean);
      if (fixed) this.fail("a slot of a Rust component is always given: put the condition inside", fixed.loc);
      const at = this.directive(slot, "slot");
      add(this.slotName(at), slot.children, slot.loc, at);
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
    const name = prop.arg?.content ?? "default";
    return name === "default" ? "children" : snake(name);
  }

  js() {
    return source({ r: this.rooted || undefined, blocks: this.blocks });
  }
}
