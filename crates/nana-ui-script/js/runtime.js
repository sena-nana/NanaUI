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
  normalizeClass,
  normalizeStyle,
  queuePostFlushCb,
  renderList,
  shallowRef,
  ssrUtils,
  toDisplayString,
  toHandlerKey,
  toRaw,
  unref,
} from "@vue/runtime-core";

const COMMIT = 0;
const CALL = 1;
const TIMER = 2;
const LOG = 3;
// `v-if` slots hold `1 + branch` (0 for none) plus this times the drops.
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

const timers = new Map();
let nextTimer = 1;
const arm = (fn, ms, args, every) => {
  const id = nextTimer++;
  const wait = Math.max(0, Number(ms) || 0);
  timers.set(id, { fn, args, wait, every });
  outbox.push(TIMER, id, wait, null);
  return id;
};
globalThis.setTimeout = (fn, ms, ...args) => arm(fn, ms, args, false);
globalThis.setInterval = (fn, ms, ...args) => arm(fn, ms, args, true);
globalThis.clearTimeout = globalThis.clearInterval = (id) => void timers.delete(id);

const calls = new Map();
let nextCall = 1;
export function invoke(name, args) {
  return new Promise((resolve, reject) => {
    const id = nextCall++;
    calls.set(id, { resolve, reject });
    outbox.push(CALL, id, String(name), plain(args, 0));
  });
}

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
  const out = {};
  for (const key of Object.keys(value)) out[key] = plain(value[key], depth + 1);
  return out;
}

const hyphenate = (name) => name.replace(/\B([A-Z])/g, "-$1").toLowerCase();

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

// ---- Scopes: one open block of a template ----

const dirty = new Set();
let flushing = false;
function flush() {
  // A parent's block opened before its children's: lower ids first, so a
  // branch that is going away is dropped before its bindings run again.
  flushing = true;
  try {
    while (dirty.size) {
      const batch = [...dirty].sort((a, b) => a.scope.id - b.scope.id);
      dirty.clear();
      for (const job of batch) if (!job.scope.dead) job.update();
    }
  } finally {
    flushing = false;
  }
}

/** Run `read` now and, when what it read changes, again before `apply`. */
function bind(scope, read, apply) {
  const effect = new ReactiveEffect(read);
  let last = effect.run();
  const job = {
    scope,
    update() {
      if (!effect.dirty) return;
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

function args(scope) {
  const { inst } = scope;
  return [inst.proxy, [], inst.props, inst.setupState, inst.data, inst.ctx, scope.locals];
}

/**
 * Open a block. `inst` is the component whose template it is written in;
 * `host` the component it is shown in, which its components have as parent.
 */
function openBlock(inst, host, template, index, locals, parent, path) {
  const block = templates[template].blocks[index];
  const scope = {
    id: nextScope++,
    inst,
    host,
    template,
    block,
    locals,
    path,
    effects: [],
    children: new Set(),
    parent,
    site: -1,
    rows: new Map(),
    // How often a branch or row was dropped: one that comes back before Rust
    // looked must not pass for the one that was there.
    drops: new Map(),
    // Handlers of `.once` events that came.
    heard: new Set(),
    dead: false,
    component: null,
  };
  scopes.set(scope.id, scope);
  parent?.children.add(scope);
  const values = block.e.map((read, slot) => {
    const isList = block.f.indexOf(slot);
    const get = () => {
      const value = read(...args(scope));
      return isList < 0 ? plain(value, 0) : list(scope, slot, value);
    };
    const apply = (value) => {
      if (block.c.includes(slot)) value = chosen(scope, slot, value);
      outbox.push(COMMIT, scope.id, slot, value);
    };
    try {
      return bind(scope, get, apply);
    } catch (error) {
      handleError(error, inst, 1);
      return null;
    }
  });
  return [scope.id, template, index, values];
}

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
    if (child.list !== slot) continue;
    const row = rows.get(child.key);
    if (!row) {
      const at = `${slot}:${String(child.key).split("\0")[0]}`;
      if (!child.dead) scope.drops.set(at, (scope.drops.get(at) ?? 0) + 1);
      kill(child);
    } else if (row.some((part, at) => !Object.is(part, child.row.value[at]))) child.row.value = row;
  }
  return keys;
}

/** The branch `slot` shows now: the others stop, and Rust closes them. */
function chosen(scope, slot, branch) {
  let drops = scope.drops.get(slot) ?? 0;
  for (const child of scope.children) {
    if (child.choice !== slot || child.branch === branch || child.dead) continue;
    kill(child);
    drops += 1;
  }
  scope.drops.set(slot, drops);
  return branch + drops * BRANCHES;
}

// The bits of `held`, as `sender` in src/bind.rs sets them.
const HELD = ["ctrl", "shift", "alt", "meta"];

/** Whether an event passes its modifiers. As in a browser, `.once` is over
 * with the first event even if the keys held were the wrong ones. */
function passes(scope, handler, held) {
  const wanted = scope.block.m?.[handler];
  if (!wanted) return true;
  if (wanted.includes("once")) {
    if (scope.heard.has(handler)) return false;
    scope.heard.add(handler);
  }
  const exact = wanted.includes("exact");
  return HELD.every((key, bit) => ((held >> bit) & 1 ? !exact || wanted.includes(key) : !wanted.includes(key)));
}

function kill(scope) {
  if (scope.dead) return;
  scope.dead = true;
  for (const effect of scope.effects) effect.stop();
  for (const child of scope.children) kill(child);
}

// ---- Components: Vue's own instances ----

const kept = new Map();
let saved = null;

const isProp = (inst, key) => {
  const [options] = inst.propsOptions;
  return options && Object.hasOwn(options, key) ? options[key] : null;
};

/** What Vue's `resolvePropValue` does to a prop its parent passes again. */
function propValue(option, value, passed) {
  if (value === undefined && Object.hasOwn(option, "default")) {
    const { default: fallback, type, skipFactory } = option;
    return typeof fallback === "function" && type !== Function && !skipFactory
      ? fallback.call(null, {})
      : fallback;
  }
  // Vue numbers its cast flags 0 (`Boolean`) and 1 (`''` is true).
  if (option[0]) {
    if (!passed && !Object.hasOwn(option, "default")) return false;
    if (option[1] && value === "") return true;
  }
  return value;
}

function passProps(inst, next) {
  for (const key of Object.keys(next)) {
    const name = camelize(key);
    const option = isProp(inst, name);
    const target = option ? toRaw(inst.props) : inst.attrs;
    const value = option ? propValue(option, next[key], true) : next[key];
    if (Object.is(target[option ? name : key], value)) continue;
    // `inst.props` is shallow reactive: writing it is what re-renders do.
    if (option) inst.props[name] = value;
    else inst.attrs[key] = value;
  }
}

const hooks = (inst, list) => list?.forEach((hook) => hook());

function openComponent(type, props, slots, scope, path) {
  const template = type.__nana;
  if (!template || !templates[template]) {
    throw new Error(`${type.__name ?? type.name ?? "component"} was not compiled for NanaUI`);
  }
  const pool = kept.get(path);
  const at = pool ? pool.findIndex((inst) => inst.type === type) : -1;
  let inst;
  if (at >= 0) {
    [inst] = pool.splice(at, 1);
    passProps(inst, props);
  } else {
    const vnode = createVNode(type, props, slots);
    if (!scope) vnode.appContext = root.app._context;
    inst = ssrUtils.createComponentInstance(vnode, scope?.host ?? null, null);
    inst.path = path;
    ssrUtils.setupComponent(inst);
    restore(inst);
    hooks(inst, inst.bm);
  }
  inst.nanaSlots = slots;
  const opened = openBlock(inst, inst, template, 0, [], scope, path);
  scopes.get(opened[0]).component = inst;
  // Rust says when it is in the tree.
  opened.push(true);
  return opened;
}

function closeComponent(inst) {
  if (inst.isUnmounted) return;
  hooks(inst, inst.bum);
  inst.scope.stop();
  hooks(inst, inst.um);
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
  helpers: { camelize, isRef, normalizeClass, renderList, styleOf, toDisplayString, toHandlerKey, unref },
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
      return openComponent(root.component, root.props ?? {}, {}, null, "/");
    }
    const scope = scopes.get(parent);
    if (!scope || scope.dead) return null;
    const at = scope.block.s[site];
    const { inst, host, template, locals } = scope;
    let opened;
    if (at.c) {
      const read = () => ({ ...at.p?.(...args(scope)) });
      let current = null;
      const props = bind(scope, read, (next) => current && passProps(current, next));
      for (const [name, handler] of Object.entries(at.on ?? {})) {
        props[name] = (...sent) => handler(...args(scope))(...sent);
      }
      const slots = {};
      for (const [name, content] of Object.entries(at.sl ?? {})) {
        const slot = () => [];
        slot.nana = { scope, block: content };
        slots[name] = slot;
      }
      opened = openComponent(at.c(...args(scope)), props, slots, scope, `${scope.path}/${at.n}`);
      current = scopes.get(opened[0]).component;
    } else if (at.o !== undefined) {
      const content = inst.nanaSlots[at.o]?.nana;
      if (content) {
        const from = content.scope;
        const props = shallowRef(null);
        const read = () => ({ ...at.p?.(...args(scope)) });
        props.value = [bind(scope, read, (next) => (props.value = [next]))];
        const inner = [...from.locals, props];
        const path = `${from.path}/${content.block}`;
        opened = openBlock(from.inst, host, from.template, content.block, inner, scope, path);
      } else if (at.b >= 0) {
        opened = openBlock(inst, host, template, at.b, locals, scope, scope.path);
      } else {
        return null;
      }
    } else if (at.l !== undefined) {
      const row = shallowRef(scope.rows.get(at.l)?.get(key));
      if (!row.value) return null;
      const path = `${scope.path}[${String(key).split("\0")[0]}]`;
      opened = openBlock(inst, host, template, at.b, [...locals, row], scope, path);
      Object.assign(scopes.get(opened[0]), { list: at.l, key, row });
    } else {
      opened = openBlock(inst, host, template, at.b, locals, scope, scope.path);
      Object.assign(scopes.get(opened[0]), { choice: at.i, branch: at.v });
    }
    return opened;
  },
  mounted(id) {
    const inst = scopes.get(id)?.component;
    if (inst && !inst.isMounted) {
      inst.isMounted = true;
      hooks(inst, inst.m);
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
  event(id, handler, payload, held) {
    const scope = scopes.get(id);
    if (!scope || scope.dead || !passes(scope, handler, held)) return;
    const fn = scope.block.h[handler](...args(scope));
    if (typeof fn === "function") callWithAsyncErrorHandling(fn, scope.inst, 5, [payload]);
  },
  settle(id, ok, value) {
    const call = calls.get(id);
    calls.delete(id);
    if (ok) call?.resolve(value);
    else call?.reject(new Error(value));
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
