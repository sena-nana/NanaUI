// The JS half of nana-ui-script. Rust calls the functions of `__nana`; they
// return values. JS never calls into Rust: what it wants done (new slot
// values, capability calls, timers, console lines) waits in `outbox`, which
// Rust takes after each call, once the microtasks have run.
import {
  ReactiveEffect,
  callWithAsyncErrorHandling,
  camelize,
  createVNode,
  handleError,
  isReactive,
  isReadonly,
  isRef,
  markRaw,
  mergeProps,
  normalizeClass,
  normalizeStyle,
  queuePostFlushCb,
  renderList,
  shallowReactive,
  shallowRef,
  ssrUtils,
  toDisplayString,
  toHandlerKey,
  toHandlers,
  toRaw,
  unref,
} from "@vue/runtime-core";

const COMMIT = 0;
const CALL = 1;
const TIMER = 2;
const LOG = 3;
export const FETCH = 4;
const CANCEL = 5;
const COMMAND = 6;
const TICK = 7;
// A slot that picks what shows holds `1 + site` (0 for none) plus this times
// the drops.
const BRANCHES = 4096;

let outbox = [];
let templates = {};
let root = null;
let nextScope = 1;
const scopes = new Map();

// ---- What the engine lacks of a browser's globals ----

const show = (value) => {
  if (typeof value === "string") return value;
  if (value instanceof Error) return `${value.name}: ${value.message}\n${value.stack ?? ""}`;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
};
const log = (level) => (...args) => outbox.push(LOG, level, args.map(show).join(" "), null);
globalThis.console = {
  debug: log("debug"),
  log: log("info"),
  info: log("info"),
  warn: log("warn"),
  error: log("error"),
};

// Of everything Rust answers later, so that one CANCEL drops any of it.
let nextAnswer = 1;

const timers = new Map();
const arm = (fn, ms, args, every) => {
  const id = nextAnswer++;
  const wait = Math.max(0, Number(ms) || 0);
  timers.set(id, { fn, args, wait, every });
  outbox.push(TIMER, id, wait, null);
  return id;
};
globalThis.setTimeout = (fn, ms, ...args) => arm(fn, ms, args, false);
globalThis.setInterval = (fn, ms, ...args) => arm(fn, ms, args, true);
globalThis.clearTimeout = globalThis.clearInterval = (id) => {
  if (timers.delete(id)) outbox.push(CANCEL, id, null, null);
};

const calls = new Map();
/**
 * A promise of Rust's answer. It rejects with `failure`, which the caller
 * makes so that its stack says who asked, or as `signal` does.
 */
export function ask(kind, first, second, failure, signal) {
  return new Promise((resolve, reject) => {
    const id = nextAnswer++;
    const abort = () => {
      calls.delete(id);
      outbox.push(CANCEL, id, null, null);
      reject(signal.reason);
    };
    signal?.addEventListener("abort", abort, { once: true });
    calls.set(id, { resolve, reject, failure, over: () => signal?.removeEventListener("abort", abort) });
    outbox.push(kind, id, first, second);
  });
}
export const invoke = (name, args) => ask(CALL, String(name), plain(args, 0), new Error(""));

// ---- Values that cross ----

/** `value` as data: what it reads is tracked by the running effect. */
function plain(value, depth) {
  switch (typeof value) {
    case "string":
    case "number":
    case "boolean":
      return value;
    case "bigint":
      return Number(value);
    case "object":
      break;
    default:
      return null;
  }
  if (value === null || depth > 16) return null;
  if (isRef(value)) return plain(value.value, depth);
  if (Array.isArray(value)) return value.map((item) => plain(item, depth + 1));
  if (value instanceof Date) return value.toISOString();
  if (value instanceof Uint8Array) return value;
  const out = {};
  for (const key of Object.keys(value)) out[key] = plain(value[key], depth + 1);
  return out;
}

const hyphenate = (name) => name.replace(/\B([A-Z])/g, "-$1").toLowerCase();
const snake = (name) => name.replace(/[-:]/g, "_").replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
const isOn = (name) => /^on[^a-z]/.test(name);

/** A `:style` as `{ "font-size": … }`, without what it leaves out. */
function styleOf(value) {
  const style = normalizeStyle(value);
  const out = {};
  if (typeof style === "string") {
    // Between declarations, not in `url(data:…;…)`.
    for (const one of style.split(/;(?![^(]*\))/)) {
      const colon = one.indexOf(":");
      if (colon > 0) out[one.slice(0, colon).trim()] = one.slice(colon + 1).trim();
    }
    return out;
  }
  for (const [name, set] of Object.entries(style ?? {})) {
    if (set !== null && set !== undefined && set !== false && set !== "") out[hyphenate(name)] = set;
  }
  return out;
}

// ---- After Rust applied it ----

let waiting = [];
/** Call `fn` when Rust has applied everything said so far. */
function afterApply(fn) {
  if (!waiting.length) outbox.push(TICK, null, null, null);
  waiting.push(fn);
}

/** Vue's `nextTick`: what changed is in the tree, so a ref's `focus()` works. */
export function nextTick(fn) {
  const applied = new Promise((resolve) => afterApply(resolve));
  return fn ? applied.then(this ? fn.bind(this) : fn) : applied;
}

// ---- Scopes: one open block of a template ----

const dirty = new Set();
let flushing = false;
function flush() {
  // A parent's block opened before its children's: lower ids first, so a
  // branch that is going away is dropped before its bindings run again.
  flushing = true;
  const updated = new Set();
  try {
    while (dirty.size) {
      const batch = [...dirty].sort((a, b) => a.scope.id - b.scope.id);
      dirty.clear();
      for (const job of batch) {
        const { scope } = job;
        if (scope.dead || !job.effect.dirty) continue;
        const { inst } = scope;
        if ((inst.bu || inst.u) && inst.isMounted && !updated.has(inst)) {
          updated.add(inst);
          hooks(inst.bu);
        }
        job.update();
      }
    }
  } finally {
    flushing = false;
  }
  // Children first, as a browser's are patched.
  const told = [...updated].filter((inst) => inst.u).sort((a, b) => b.uid - a.uid);
  if (told.length) afterApply(() => told.forEach((inst) => inst.isUnmounted || hooks(inst.u)));
}

/** Run `read` now and, when what it read changes, again before `apply`. */
function bind(scope, read, apply) {
  if (scope.once) return read();
  const effect = new ReactiveEffect(read);
  let last = effect.run();
  const job = {
    scope,
    effect,
    update() {
      let value;
      try {
        value = effect.run();
      } catch (error) {
        handleError(error, scope.inst, 1);
        return;
      }
      if (Object.is(value, last) && (typeof value !== "object" || value === null)) return;
      last = value;
      apply(value);
    },
  };
  effect.scheduler = () => {
    if (scope.dead) return;
    dirty.add(job);
    if (!flushing) queuePostFlushCb(flush);
  };
  scope.effects.push(effect);
  return last;
}

function args(scope, locals = scope.locals) {
  const { inst } = scope;
  return [inst.proxy, [], inst.props, inst.setupState, inst.data, inst.ctx, locals];
}

/**
 * What a slot of a block does besides holding a value (`k` of a block):
 * `read` runs in the slot's effect and what it answers is compared, `take`
 * makes what Rust gets of it.
 */
const KINDS = {
  // Which branch of a `v-if`.
  branch: { read: (_scope, value) => value, take: (scope, slot, value) => chosen(scope, slot, value, value) },
  // The same site for each `:key`.
  key: { read: (_scope, value) => value, take: (scope, slot, value) => chosen(scope, slot, value, 1) },
  // The same site for each component of `:is`; none for none.
  is: { read: (_scope, value) => value, take: (scope, slot, value) => chosen(scope, slot, value, value ? 1 : 0) },
  // What `<slot>` shows: the content given, or its own (`null`).
  outlet: {
    read: (scope, name) => scope.inst.contents[name] ?? null,
    take: (scope, slot, content, [, named, own]) => {
      const shown = chosen(scope, slot, content, content || own ? 1 : 0);
      // `null`: it never changes, and Rust watches nothing.
      return named || scope.inst.contentsVary ? shown : null;
    },
  },
  list: { read: (_scope, value) => value, take: list },
  spread: { read: given, take: (scope, slot, value) => (scope.handlers.set(slot, value.on), value.out) },
  typed: { read: (_scope, value) => plain(value, 0), take: typed },
};
const VALUE = { read: (_scope, value) => plain(value, 0), take: (_scope, _slot, value) => value };

/**
 * Open a block. `inst` is the component whose template it is written in;
 * `host` the component it is shown in, which its components have as parent.
 */
function openBlock(inst, host, template, index, locals, parent, path, once = false) {
  const block = templates[template].blocks[index];
  const scope = {
    id: nextScope++,
    inst,
    host,
    template,
    block,
    locals,
    path,
    // Under `v-once`: nothing is read again.
    once,
    effects: [],
    children: new Set(),
    parent,
    // What each slot that picks shows now, and its number.
    shown: new Map(),
    rows: new Map(),
    // How often a branch or row was dropped: one that comes back before Rust
    // looked must not pass for the one that was there.
    drops: new Map(),
    // Listeners that came with an object, by slot and name; and the names,
    // whose place is their number.
    handlers: new Map(),
    listeners: [],
    // Text whose `.number` or `.trim` is the model, by slot.
    typed: new Map(),
    // Handlers of `.once` events that came.
    heard: new Set(),
    // Undo for template refs.
    unref: [],
    dead: false,
    component: null,
  };
  scopes.set(scope.id, scope);
  parent?.children.add(scope);
  const values = block.e.map((read, slot) => {
    const extra = block.k?.[slot];
    // Most components are given nothing for their root.
    if (extra?.[0] === "spread" && !read && !mayBeGiven(inst)) return null;
    const kind = extra ? KINDS[extra[0]] : VALUE;
    try {
      const get = () => kind.read(scope, read?.(...args(scope)), slot, extra);
      const first = bind(scope, get, (value) => {
        outbox.push(COMMIT, scope.id, slot, kind.take(scope, slot, value, extra));
      });
      return kind.take(scope, slot, first, extra);
    } catch (error) {
      handleError(error, inst, 1);
      return null;
    }
  });
  block.r?.forEach((ref, at) => ref.c || setRef(scope, ref, handle(scope.id, at)));
  return [scope.id, template, index, values];
}

const dropped = (scope, at) => scope.drops.set(at, (scope.drops.get(at) ?? 0) + 1);

/** The keys of a `v-for`; rows already open get their new item. */
function list(scope, slot, entries) {
  const rows = new Map();
  const keys = [];
  for (const [key, row] of entries) {
    const plainKey = typeof key === "number" ? key : String(key);
    const drops = scope.drops.get(`${slot}:${plainKey}`);
    const id = drops ? `${plainKey}\0${drops}` : plainKey;
    if (rows.has(id)) continue;
    rows.set(id, row);
    keys.push(id);
  }
  scope.rows.set(slot, rows);
  for (const child of scope.children) {
    if (child.slot !== slot) continue;
    const row = rows.get(child.key);
    if (row) refill(child.row, row);
    else if (!child.dead) {
      dropped(scope, `${slot}:${String(child.key).split("\0")[0]}`);
      kill(child);
    }
  }
  return keys;
}

function refill(ref, row) {
  if (row.some((part, at) => !Object.is(part, ref.value[at]))) ref.value = row;
}

/**
 * The number of what `slot` shows now: `index`, 0 for nothing, and the
 * drops. What it showed as another `identity` stops, and Rust closes it.
 */
function chosen(scope, slot, identity, index) {
  const before = scope.shown.get(slot);
  if (before && !Object.is(before.identity, identity)) {
    for (const child of scope.children) {
      if (child.slot !== slot || child.dead) continue;
      kill(child);
      dropped(scope, slot);
    }
  }
  const number = index + (scope.drops.get(slot) ?? 0) * BRANCHES;
  scope.shown.set(slot, { identity, number });
  return number;
}

function kill(scope) {
  if (scope.dead) return;
  scope.dead = true;
  for (const effect of scope.effects) effect.stop();
  for (const child of scope.children) kill(child);
  for (const undo of scope.unref) undo();
}

// ---- Events ----

// The bits of `held`, as `sender` in src/bind.rs sets them.
const HELD = ["ctrl", "shift", "alt", "meta"];
// The keys held at the event that runs now: a component's `emit` does not
// carry them.
let held = 0;

const holds = (wanted) => {
  const exact = wanted.includes("exact");
  return HELD.every((key, bit) => ((held >> bit) & 1 ? !exact || wanted.includes(key) : !wanted.includes(key)));
};

/** Whether an event passes its modifiers. As in a browser, `.once` is over
 * with the first event even if the keys held were the wrong ones. */
function passes(scope, handler, wanted) {
  if (wanted.includes("once")) {
    if (scope.heard.has(handler)) return false;
    scope.heard.add(handler);
  }
  return holds(wanted);
}

const CASTS = {
  trim: (value) => (typeof value === "string" ? value.trim() : value),
  number: (value) => (Number.isNaN(parseFloat(value)) ? value : parseFloat(value)),
};

/** What a field with `v-model.number` shows: `1.` while it is typed. */
function typed(scope, slot, value) {
  const last = scope.typed.get(slot);
  if (last && Object.is(last.value, value)) return last.text;
  scope.typed.delete(slot);
  return value;
}

function heard(scope, handler, payload) {
  const { block, inst } = scope;
  const own = block.h.length;
  if (handler >= own) {
    const [slot, name] = scope.listeners[handler - own];
    if (name.endsWith("Once") && !passes(scope, handler, ["once"])) return;
    const fn = scope.handlers.get(slot)?.[name];
    if (fn) callWithAsyncErrorHandling(fn, inst, 5, [payload]);
    return;
  }
  const wanted = block.m?.[handler];
  if (Array.isArray(wanted)) {
    if (!passes(scope, handler, wanted)) return;
  } else if (wanted) {
    const value = wanted.casts.reduce((given, name) => CASTS[name](given), payload);
    scope.typed.set(wanted.slot, { text: payload, value });
    payload = value;
  }
  const fn = block.h[handler](...args(scope));
  if (typeof fn === "function") callWithAsyncErrorHandling(fn, inst, 5, [payload]);
}

// ---- Template refs ----

/** What a control's `ref` holds. Rust runs a command when what JS changed
 * before it has been applied. */
function handle(id, at) {
  const command = (name) => (...sent) => void outbox.push(COMMAND, id, at, [name, ...sent.map((v) => plain(v, 0))]);
  const names = ["focus", "blur", "select", "scrollIntoView", "scrollTo"];
  return markRaw(Object.fromEntries(names.map((name) => [name, command(name)])));
}

/** Give `value` to a template ref, and take it back when `until` closes. */
function setRef(scope, ref, value, until = scope) {
  const { inst } = scope;
  const to = ref.n(...args(scope));
  if (typeof to === "function") {
    const tell = (given) => callWithAsyncErrorHandling(to, inst, 12, [given, inst.refs]);
    tell(value);
    until.unref.push(() => tell(null));
    return;
  }
  const state = toRaw(inst.setupState);
  const own = isRef(to) ? to : typeof to === "string" && Object.hasOwn(state, to) ? state[to] : null;
  const write = (given) => {
    if (typeof to === "string") inst.refs[to] = given;
    // `useTemplateRef` is written through `refs`.
    if (isRef(own) && !isReadonly(own)) own.value = given;
  };
  if (!ref.l) {
    write(value);
    const now = () => (isRef(own) ? own.value : inst.refs[to]);
    until.unref.push(() => toRaw(now()) === toRaw(value) && write(null));
    return;
  }
  const current = toRaw(isRef(own) ? own.value : inst.refs[to]);
  const all = Array.isArray(current) ? current : [];
  if (all !== current) write(all);
  all.push(value);
  until.unref.push(() => {
    const at = all.indexOf(value);
    if (at >= 0) all.splice(at, 1);
  });
}

// ---- What an element is given besides its own bindings ----

const mayBeGiven = (inst) => inst.varies || inst.shown || Object.keys(toRaw(inst.attrs)).length > 0;

const isAttrs = (inst, part) => toRaw(part) === toRaw(inst.attrs);

/**
 * `parts` in order as one object, and after them, for a component's root,
 * what the component was given and does not declare. A class is of the
 * template it is written in, so those stay apart.
 */
function merged(scope, parts, root) {
  const { inst } = scope;
  const all = parts ? [...parts] : [];
  if (root && inst.inheritAttrs !== false && !all.some((part) => isAttrs(inst, part))) all.push(inst.attrs);
  const looks = [];
  for (const part of all) {
    if (isAttrs(inst, part)) looks.push(...(inst.looks?.value ?? []));
    else if (part?.class !== undefined) looks.push([scope.template, normalizeClass(part.class)]);
  }
  return { props: mergeProps(...all), looks };
}

/** The value of a `spread` slot, and the listeners it stands for. */
function given(scope, parts, slot, [, root]) {
  const { inst } = scope;
  const { props, looks } = merged(scope, parts, root);
  const [attrs, on, events] = [{}, {}, []];
  let style = null;
  for (const [name, value] of Object.entries(props)) {
    if (name === "class" || name === "key" || name === "ref" || name.startsWith("$")) continue;
    if (name === "style") style = styleOf(value);
    else if (!isOn(name)) attrs[snake(name)] = plain(value, 0);
    else if (value) {
      on[name] = value;
      let at = scope.listeners.findIndex(([of, other]) => of === slot && other === name);
      if (at < 0) at = scope.listeners.push([slot, name]) - 1;
      const event = name.slice(2).replace(/(.)Once$/, "$1");
      events.push([snake(event[0].toLowerCase() + event.slice(1)), scope.block.h.length + at]);
    }
  }
  const out = { a: attrs, o: events };
  if (looks.length) {
    // In its own template a class given from outside means something too.
    const text = looks.map(([, names]) => names).join(" ");
    out.k = [[scope.template, text], ...looks.filter(([of]) => of !== scope.template)];
  }
  if (style) out.y = style;
  if (root && inst.shown) out.v = inst.shown.value;
  // What it is made of can change, and then the element is built again.
  if (parts || inst.varies) {
    const names = [...Object.keys(attrs), "", ...events.map(([name]) => name), "", ...(out.k ?? []).map(([of]) => of)];
    out.s = [...names, style ? "style" : "", "v" in out].join("\n");
  }
  return { out, on };
}

// ---- Components: Vue's own instances ----

const kept = new Map();
let saved = null;

/** What Vue's `resolvePropValue` does to a prop its parent passes again. */
function propValue(option, name, value, passed) {
  if (value === undefined && Object.hasOwn(option, "default")) {
    const { default: fallback, type, skipFactory } = option;
    return typeof fallback === "function" && type !== Function && !skipFactory
      ? fallback.call(null, {})
      : fallback;
  }
  // Vue numbers its cast flags 0 (`Boolean`) and 1 (`''` is true).
  if (option[0]) {
    if (!passed && !Object.hasOwn(option, "default")) return false;
    if (option[1] && (value === "" || value === hyphenate(name))) return true;
  }
  return value;
}

/** Whether `emit` calls this listener, so that it is no attribute. */
const isEmitted = ({ emitsOptions: emits }, name) => {
  if (!emits || !isOn(name)) return false;
  const event = name.slice(2).replace(/(.)Once$/, "$1");
  const lower = event[0].toLowerCase() + event.slice(1);
  return [lower, hyphenate(event), event].some((one) => Object.hasOwn(emits, one));
};

/** `next` is all a component is given now: Vue's `updateProps`. */
function passProps(inst, next) {
  const [options] = inst.propsOptions;
  const before = inst.vnode.props ?? {};
  // Where `emit` finds its listeners.
  inst.vnode.props = next;
  const set = (key, value, passed) => {
    if (key === "key" || key === "ref") return;
    const name = camelize(key);
    const option = options && Object.hasOwn(options, name) ? options[name] : null;
    if (option) {
      const resolved = propValue(option, name, value, passed);
      // `inst.props` is shallow reactive: writing it is what re-renders do.
      if (!Object.is(toRaw(inst.props)[name], resolved)) inst.props[name] = resolved;
    } else if (!passed) delete inst.attrs[key];
    else if (!isEmitted(inst, key) && !Object.is(toRaw(inst.attrs)[key], value)) inst.attrs[key] = value;
  };
  for (const key of Object.keys(before)) if (!Object.hasOwn(next, key)) set(key, undefined, false);
  for (const key of Object.keys(next)) set(key, next[key], true);
}

const hooks = (list) => list?.forEach((hook) => hook());

/** Have `inst[name]` reactive by key: Vue renders again instead. */
function track(inst, name) {
  let value = inst[name];
  Object.defineProperty(inst, name, {
    configurable: true,
    get: () => value,
    set: (next) => (value = shallowReactive(next)),
  });
}

/** The component a template names. */
function component(inst, type) {
  if (typeof type !== "string") return toRaw(type) ?? null;
  const names = [type, camelize(type), toHandlerKey(camelize(type)).slice(2)];
  const own = [inst.type.components, inst.appContext.components];
  for (const known of own) {
    const name = known && names.find((one) => Object.hasOwn(known, one));
    if (name) return known[name];
  }
  if (names.includes(inst.type.name ?? inst.type.__name)) return inst.type;
  console.warn(`no component is named ${type}`);
  return null;
}

/** `v`: what a site gives a component, as `passed` reads it. */
function openComponent(type, v, contents, scope, path) {
  const template = type.__nana;
  if (!template || !templates[template]) {
    throw new Error(`${type.__name ?? type.name ?? "component"} was not compiled for NanaUI`);
  }
  const pool = kept.get(path);
  const at = pool ? pool.findIndex((inst) => inst.type === type) : -1;
  const slots = slotFunctions(contents.now);
  let inst;
  if (at >= 0) {
    [inst] = pool.splice(at, 1);
  } else {
    const vnode = createVNode(type, v.props, slots);
    if (!scope) vnode.appContext = root.app._context;
    inst = ssrUtils.createComponentInstance(vnode, scope?.host ?? null, null);
    inst.path = path;
    inst.refs = {};
    inst.n = nextTick.bind(null);
    track(inst, "attrs");
    track(inst, "slots");
  }
  inst.varies = v.varies;
  inst.looks = v.looks || v.varies ? shallowRef(v.looks) : null;
  inst.shown = v.shown === undefined ? null : shallowRef(v.shown);
  inst.contents = contents.now;
  inst.contentsVary = contents.vary;
  if (at >= 0) passProps(inst, v.props);
  else {
    ssrUtils.setupComponent(inst);
    inst.vnode.props = v.props;
    restore(inst);
    hooks(inst.bm);
  }
  if (!templates[template].r && inst.inheritAttrs !== false) stray(inst);
  const opened = openBlock(inst, inst, template, 0, [], scope, path);
  scopes.get(opened[0]).component = inst;
  // Rust says when it is in the tree.
  opened.push(true);
  return opened;
}

/** Say what no element shows. */
function stray(inst) {
  const names = Object.keys(toRaw(inst.attrs));
  if (inst.shown) names.push("v-show");
  if (process.env.NODE_ENV === "production" || !names.length) return;
  const name = inst.type.__name ?? inst.type.name;
  console.warn(`<${name}> has no single root element to take ${names.join(", ")}; bind $attrs where they belong`);
}

/** What a site gives its component; read again when it changes. */
function passed(scope, at, listeners) {
  const { inst } = scope;
  const parts = at.p?.(...args(scope));
  const { props, looks } = merged(scope, parts, at.g);
  for (const [name, listen] of listeners) {
    props[name] = props[name] ? [].concat(props[name], listen) : listen;
  }
  let shown;
  if (at.v) shown = at.v(...args(scope));
  if (at.g && inst.shown) shown = inst.shown.value && shown !== false;
  return { props, looks: looks.length ? looks : null, shown, varies: Boolean(at.x || (at.g && inst.varies)) };
}

const slotFunctions = (contents) => Object.fromEntries(Object.keys(contents).map((name) => [name, () => []]));

/**
 * What a site puts into the slots of its component, by name. The same
 * content stays the same object, which is what a `<slot>` compares.
 */
function filled(scope, at, before) {
  const now = {};
  const add = (slot, id, row) => {
    const locals = row ? [...scope.locals, row] : scope.locals;
    const name = typeof slot.n === "function" ? slot.n(...args(scope, locals)) : slot.n;
    const same = before?.[name];
    if (same?.id === id) {
      if (row) refill(same.row, row.value);
      now[name] = same;
    } else now[name] = { scope, block: slot.b, id, row };
  };
  at.sl.forEach((slot, index) => {
    if (slot.i && !slot.i(...args(scope))) return;
    if (slot.l) slot.l(...args(scope)).forEach((row, nth) => add(slot, `${index}/${nth}`, shallowRef(row)));
    else add(slot, `${index}`, null);
  });
  return now;
}

/** Have the reactive `target` hold what `next` does. */
function become(target, next, same = Object.is) {
  const now = toRaw(target);
  for (const name of Object.keys(now)) if (!Object.hasOwn(next, name)) delete target[name];
  for (const [name, value] of Object.entries(next)) {
    if (!Object.hasOwn(now, name) || !same(now[name], value)) target[name] = value;
  }
}

function openSite(scope, at, type, path) {
  let inst = null;
  const listeners = at.on.map(([name, handler, wanted]) => [
    name,
    (...sent) => (!wanted || holds(wanted) ? handler(...args(scope))(...sent) : undefined),
  ]);
  const v = bind(scope, () => passed(scope, at, listeners), (next) => {
    if (!inst) return;
    passProps(inst, next.props);
    if (inst.looks && JSON.stringify(inst.looks.value) !== JSON.stringify(next.looks)) inst.looks.value = next.looks;
    if (inst.shown) inst.shown.value = next.shown;
  });
  const contents = { now: at.sl.length ? null : {}, vary: Boolean(at.d) };
  if (at.d) {
    const now = shallowReactive({});
    let last = null;
    const read = () => (last = filled(scope, at, last));
    become(now, bind(scope, read, (next) => {
      become(now, next);
      // A slot function says no more than that there is content.
      if (inst) become(inst.slots, slotFunctions(next), () => true);
    }));
    contents.now = now;
  } else contents.now ??= filled(scope, at, null);
  const opened = openComponent(type, v, contents, scope, path);
  inst = scopes.get(opened[0]).component;
  if (at.f !== undefined) {
    setRef(scope, scope.block.r[at.f], ssrUtils.getComponentPublicInstance(inst), scopes.get(opened[0]));
  }
  return opened;
}

function closeComponent(inst) {
  if (inst.isUnmounted) return;
  hooks(inst.bum);
  inst.scope.stop();
  hooks(inst.um);
  inst.isUnmounted = true;
}

// ---- Hot reload ----

const eachState = (inst, visit) => {
  const state = toRaw(inst.setupState);
  for (const name of Object.keys(state)) {
    const value = state[name];
    // `props` is readonly, and a computed follows from the rest.
    if (isReadonly(value)) continue;
    if (isRef(value) ? !value.effect && !("_dirty" in value) : isReactive(value)) {
      visit(name, value);
    }
  }
};

function restore(inst) {
  const state = saved?.components[inst.path]?.shift();
  if (!state) return;
  eachState(inst, (name, value) => {
    if (!Object.hasOwn(state, name)) return;
    if (isRef(value)) value.value = state[name];
    else Object.assign(value, state[name]);
  });
}

const json = (value) => {
  try {
    return JSON.stringify(value);
  } catch {
    return undefined;
  }
};

const pinia = () => root?.app.config.globalProperties.$pinia;

/** What the next engine starts from after a script change. */
function snapshot() {
  const components = {};
  for (const { component: inst } of scopes.values()) {
    if (!inst) continue;
    const state = {};
    eachState(inst, (name, value) => {
      const text = json(isRef(value) ? value.value : value);
      if (text !== undefined) state[name] = JSON.parse(text);
    });
    (components[inst.path] ??= []).push(state);
  }
  return JSON.stringify({ components, pinia: pinia()?.state.value });
}

// ---- Called by Rust ----

globalThis.__nana = {
  /** What compiled templates call. */
  helpers: {
    camelize,
    component,
    isRef,
    normalizeClass,
    renderList,
    styleOf,
    toDisplayString,
    toHandlerKey,
    toHandlers,
    unref,
  },
  take() {
    const taken = outbox;
    outbox = [];
    return taken;
  },
  templates(next) {
    templates = next;
  },
  /** Every block's structure, which only Rust reads. */
  structure() {
    const nodes = (template) => template.blocks.map((block) => block.n);
    return Object.fromEntries(Object.entries(templates).map(([id, t]) => [id, nodes(t)]));
  },
  resume(text) {
    saved = JSON.parse(text);
    if (saved.pinia && pinia()) pinia().state.value = saved.pinia;
  },
  snapshot,
  /** New templates, same scripts: instances stay and their views reopen. */
  detach() {
    for (const scope of [...scopes.values()].sort((a, b) => a.id - b.id)) {
      kill(scope);
      const inst = scope.component;
      if (!inst) continue;
      if (kept.has(inst.path)) kept.get(inst.path).push(inst);
      else kept.set(inst.path, [inst]);
    }
    scopes.clear();
  },
  open(parent, site, key) {
    if (parent === 0) {
      if (!root) throw new Error("the entry script did not call createApp(…).mount()");
      const contents = { now: {}, vary: false };
      return openComponent(root.component, { props: root.props ?? {}, looks: null, varies: false }, contents, null, "/");
    }
    const scope = scopes.get(parent);
    if (!scope || scope.dead) return null;
    const at = scope.block.s[site];
    const { inst, host, template, locals, block } = scope;
    const slot = at.i ?? at.l;
    const kind = at.i === undefined ? null : block.k[at.i][0];
    const once = scope.once || at.o;
    let opened;
    if (at.c) {
      const type = component(inst, at.c(...args(scope)));
      if (!type) return null;
      return openSite(scope, at, type, `${scope.path}/${at.n}`);
    }
    if (kind === "outlet") {
      const content = scope.shown.get(slot).identity;
      if (content) {
        const from = content.scope;
        const props = shallowRef(null);
        const read = () => at.p?.(...args(scope)) ?? [];
        const taken = (parts) => [parts.length === 1 ? { ...parts[0] } : mergeProps(...parts)];
        props.value = taken(bind(scope, read, (next) => (props.value = taken(next))));
        const inner = content.row ? [...from.locals, content.row, props] : [...from.locals, props];
        const path = `${from.path}/${content.block}`;
        opened = openBlock(from.inst, host, from.template, content.block, inner, scope, path, once || from.once);
      } else if (at.b === undefined) return null;
    }
    if (at.l !== undefined) {
      const row = shallowRef(scope.rows.get(slot)?.get(key));
      if (!row.value) return null;
      const path = `${scope.path}[${String(key).split("\0")[0]}]`;
      opened = openBlock(inst, host, template, at.b, [...locals, row], scope, path, once);
      Object.assign(scopes.get(opened[0]), { key, row });
    }
    opened ??= openBlock(inst, host, template, at.b, locals, scope, scope.path, once);
    scopes.get(opened[0]).slot = slot;
    return opened;
  },
  mounted(id) {
    const inst = scopes.get(id)?.component;
    if (inst && !inst.isMounted) {
      inst.isMounted = true;
      hooks(inst.m);
    }
    if (inst && !inst.parent) {
      for (const pool of kept.values()) pool.forEach(closeComponent);
      kept.clear();
      saved = null;
    }
  },
  close(id) {
    const scope = scopes.get(id);
    if (!scope) return;
    for (const child of [...scope.children]) this.close(child.id);
    kill(scope);
    scope.parent?.children.delete(scope);
    scopes.delete(id);
    if (scope.component) closeComponent(scope.component);
  },
  event(id, handler, payload, keys) {
    const scope = scopes.get(id);
    if (!scope || scope.dead) return;
    held = keys;
    try {
      heard(scope, handler, payload);
    } finally {
      held = 0;
    }
  },
  ticked() {
    const now = waiting;
    waiting = [];
    for (const fn of now) fn();
  },
  settle(id, ok, value) {
    const call = calls.get(id);
    if (!call) return;
    calls.delete(id);
    call.over();
    if (ok) return void call.resolve(value);
    call.failure.message = value;
    call.reject(call.failure);
  },
  timer(id) {
    const timer = timers.get(id);
    if (!timer) return;
    if (timer.every) outbox.push(TIMER, id, timer.wait, null);
    else timers.delete(id);
    timer.fn(...timer.args);
  },
};

export function mountRoot(app, component, props) {
  root = { app, component, props };
}
