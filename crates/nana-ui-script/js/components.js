// Components: Vue's own instances, whose templates Rust shows.
import {
  camelize,
  createVNode,
  onUnmounted,
  proxyRefs,
  shallowReactive,
  shallowRef,
  ssrUtils,
  toHandlerKey,
  toRaw,
} from "@vue/runtime-core";
import { openScope, refill, waiting } from "./blocks.js";
import { holds, setRef } from "./events.js";
import { hooks } from "./lifecycle.js";
import { hyphenate, isOn, nextTick, report } from "./outbox.js";
import { reopened, restore } from "./reload.js";
import { args, bind, newScope, owned, scopes, templateOf } from "./scopes.js";
import { merged } from "./spread.js";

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
export function component(inst, type) {
  if (typeof type !== "string") return toRaw(type) ?? null;
  const names = [type, camelize(type), toHandlerKey(camelize(type)).slice(2)];
  const own = [inst.type.components, inst.appContext.components, inst.type.__builtin];
  for (const known of own) {
    const name = known && names.find((one) => Object.hasOwn(known, one));
    if (name) return known[name];
  }
  if (names.includes(inst.type.name ?? inst.type.__name)) return inst.type;
  console.warn(`no component is named ${type}`);
  return null;
}

/** `v`: what a site gives a component, as `passed` reads it. `app`: that of
 * the root component, which has no `scope` to open in. */
export function openComponent(type, v, contents, scope, path, app) {
  const template = type.__nana;
  if (!template || !templateOf(template)) {
    throw new Error(`${type.__name ?? type.name ?? "component"} was not compiled for NanaUI`);
  }
  let inst = reopened(type, path);
  const again = Boolean(inst);
  if (!again) {
    const vnode = createVNode(type, v.props, slotFunctions(contents.now));
    if (app) vnode.appContext = app._context;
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
  if (again) passProps(inst, v.props);
  else {
    // Vue would say that an async `setup` needs a `<Suspense>`.
    inst.suspense = {};
    ssrUtils.setupComponent(inst);
    inst.vnode.props = v.props;
    if (inst.asyncDep) awaited(inst);
    else begin(inst);
  }
  if (!templateOf(template).r && inst.inheritAttrs !== false) stray(inst);
  const show = (parent) => shown(inst, newScope(inst, inst, template, 0, [], parent, path));
  if (!inst.ready || inst.ready.value) {
    const own = show(scope);
    own.component = inst;
    return openShown(own);
  }
  const wait = waiting(inst, inst, scope, path, () => inst.ready.value, (parent) => openShown(show(parent)));
  wait.component = inst;
  return openScope(wait);
}

function shown(inst, scope) {
  scope.shows = inst;
  return scope;
}

/** Have Rust say when the component that `scope` shows is in the tree. */
const openShown = (scope) => [...openScope(scope), true];

function begin(inst) {
  if (inst.render && inst.render !== inst.type.render) {
    throw new Error(`${nameOf(inst)}: setup() returned a render function; what a component shows here is its <template>`);
  }
  restore(inst);
  hooks(inst.bm);
}

const nameOf = ({ type }) => `<${type.__name ?? type.name ?? "component"}>`;

/** Go on with `inst` when its `setup` is through. */
function awaited(inst) {
  const ready = (inst.ready = shallowRef(false));
  const release = hold(inst);
  const { data, computed, methods, watch } = inst.type;
  if (data || computed || methods || watch) {
    throw new Error("an async setup() with data, computed, methods or watch beside it is not supported");
  }
  inst.asyncDep
    .then((state) => {
      if (inst.isUnmounted) return;
      if (typeof state === "function") inst.render = state;
      inst.setupState = proxyRefs(state ?? {});
      begin(inst);
      ready.value = true;
    })
    .catch((error) => report(error, inst, 0))
    .then(() => release?.());
}

/** Say what no element shows. */
function stray(inst) {
  const names = Object.keys(toRaw(inst.attrs));
  if (inst.shown) names.push("v-show");
  if (process.env.NODE_ENV === "production" || !names.length) return;
  console.warn(`${nameOf(inst)} has no single root element to take ${names.join(", ")}; bind $attrs where they belong`);
}

/** Keep the `<Suspense>` above `inst` waiting. What it returns ends that, and
 * so does the end of `inst`. `null` without one. */
export function hold(inst) {
  let release = inst.parent?.provides["nana:suspense"]?.();
  if (!release) return null;
  const once = () => {
    release?.();
    release = null;
  };
  onUnmounted(once, inst);
  return once;
}

/** What a site gives its component; read again when it changes. */
function passed(scope, at, listeners) {
  const { inst } = scope;
  const parts = at.p?.(...args(scope));
  const { props, looks } = merged(scope, parts, at.g, at.k);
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

/** Open the component of a site of `scope`, in the scope `parent`. */
export function openSite(scope, at, type, path, parent = scope) {
  let inst = null;
  const listeners = at.on.map(([name, handler, wanted]) => [
    name,
    (...sent) => {
      if (wanted && !holds(wanted)) return undefined;
      const fn = handler(...args(scope));
      // `@pick="props.pick"`, and there is none.
      return typeof fn === "function" ? fn(...sent) : undefined;
    },
  ]);
  const read = () => passed(scope, at, listeners);
  let v;
  try {
    v = bind(scope, read, (next) => {
      if (!inst) return;
      passProps(inst, next.props);
      if (inst.looks && JSON.stringify(inst.looks.value) !== JSON.stringify(next.looks)) inst.looks.value = next.looks;
      if (inst.shown) inst.shown.value = next.shown;
    });
  } catch {
    // It opens once there is something to give it. The scope that waits for
    // that reads it again, and reports the error.
    const open = (within) => owned(scope, () => openSite(scope, at, type, path, within));
    let ready = false;
    return openScope(waiting(scope.inst, scope.host, parent, path, () => ready || (read(), (ready = true)), open));
  }
  const contents = { now: at.sl?.length ? null : {}, vary: Boolean(at.d) };
  if (at.through) {
    // An async component passes on what it holds.
    Object.assign(contents, { now: scope.inst.contents, vary: scope.inst.contentsVary });
  } else if (at.d) {
    const now = shallowReactive({});
    let last = null;
    const fill = () => (last = filled(scope, at, last));
    try {
      const first = bind(scope, fill, (next) => {
        become(now, next);
        // A slot function says no more than that there is content.
        if (inst) become(inst.slots, slotFunctions(next), () => true);
      });
      become(now, first);
    } catch (error) {
      report(error, scope.host, 1);
    }
    contents.now = now;
  } else contents.now ??= filled(scope, at, null);
  const opened = openComponent(type, v, contents, parent, path);
  inst = scopes.get(opened[0]).component;
  const give = (to, held) => to(ssrUtils.getComponentPublicInstance(held), scopes.get(opened[0]));
  if (at.f !== undefined) {
    const to = (value, of) => setRef(scope, scope.block.r[at.f], value, of);
    // The ref of an async component is what it loaded.
    if (type.__asyncLoader) inst.give = to;
    else give(to, inst);
  }
  if (at.through && scope.inst.give) give(scope.inst.give, inst);
  return opened;
}

export const ASYNC = "nana:async";
/** What `defineAsyncComponent` of vue.js shows: a component, and another once
 * the first is there, which is given all that it is given itself. */
export const ASYNC_TEMPLATE = {
  r: true,
  blocks: [
    {
      e: [(_ctx, _cache, _props, setup) => setup.shown.type],
      s: [{ i: 0, b: 1 }],
      k: { 0: ["is"] },
      n: [{ t: "$if", v: 0, s: [0] }],
    },
    {
      e: [],
      s: [
        {
          c: (_ctx, _cache, _props, setup) => setup.shown.type,
          n: "Async#0",
          p: (ctx, _cache, _props, setup) => [setup.shown.props ?? ctx.$attrs],
          on: [],
          x: true,
          g: true,
          through: true,
        },
      ],
      n: [{ t: "$open", s: 0 }],
    },
  ],
};
