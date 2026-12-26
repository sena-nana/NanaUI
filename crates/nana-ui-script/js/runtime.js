// The JS half of nana-ui-script: the functions of `__nana`, which Rust calls.
import {
  camelize,
  isRef,
  mergeProps,
  normalizeClass,
  renderList,
  shallowRef,
  toDisplayString,
  toHandlerKey,
  toHandlers,
  unref,
} from "@vue/runtime-core";
import { OWN, openScope, remove, rowKey } from "./blocks.js";
import { ASYNC, ASYNC_TEMPLATE, component, openComponent, openSite } from "./components.js";
import { heard, withKeys } from "./events.js";
import { forget, isKept } from "./keep-alive.js";
import { activate, gone, hooks } from "./lifecycle.js";
import { due, report, settle, styleOf, take, ticked } from "./outbox.js";
import { detach, reloaded, resume, snapshot } from "./reload.js";
import { args, bind, eachTemplate, kill, newScope, owned, scopes, setTemplates } from "./scopes.js";

let root = null;
export function mountRoot(app, type, props) {
  root = { app, type, props };
}
const pinia = () => root?.app.config.globalProperties.$pinia;

/** Open what `<slot>` shows: its content, whose block is of another scope,
 * or its own. */
function openOutlet(scope, at, once) {
  const content = scope.shown.get(at.i).identity;
  if (!content) return null;
  const from = content.scope;
  const props = shallowRef([{}]);
  const taken = (parts) => [parts.length === 1 ? { ...parts[0] } : mergeProps(...parts)];
  try {
    const read = () => at.p?.(...args(scope)) ?? [];
    props.value = taken(bind(scope, read, (next) => (props.value = taken(next))));
  } catch (error) {
    report(error, scope.host, 1);
  }
  const locals = content.row ? [...from.locals, content.row, props] : [...from.locals, props];
  const path = `${from.path}/${content.block}`;
  return newScope(from.inst, scope.host, from.template, content.block, locals, scope, path, once || from.once);
}

/** The scope that `site` of `scope` opens for `key`, if there is something. */
function siteScope(scope, at, key) {
  const { inst, host, template, locals, block } = scope;
  const once = scope.once || at.o;
  if (at.i !== undefined && block.k[at.i][0] === "outlet") {
    const content = openOutlet(scope, at, once);
    if (content || at.b === undefined) return content;
  }
  if (at.l !== undefined) {
    const row = shallowRef(scope.rows?.get(at.l)?.get(key));
    if (!row.value) return null;
    const made = newScope(inst, host, template, at.b, [...locals, row], scope, `${scope.path}[${rowKey(key)}]`, once);
    return Object.assign(made, { key, row });
  }
  // What a Rust component passes to the slot it fills.
  const inner = at.a ? [...locals, shallowRef([key])] : locals;
  return newScope(inst, host, template, at.b, inner, scope, scope.path, once);
}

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
  take,
  templates(next) {
    setTemplates({ ...next, ...OWN, [ASYNC]: ASYNC_TEMPLATE });
  },
  /** Every block's structure, which only Rust reads. */
  structure() {
    return Object.fromEntries(eachTemplate().map(([id, { blocks }]) => [id, blocks.map((block) => block.n)]));
  },
  resume(text) {
    const saved = JSON.parse(text);
    resume(saved);
    if (saved.pinia && pinia()) pinia().state.value = saved.pinia;
  },
  snapshot: () => snapshot(pinia()),
  detach,
  open(parent, site, key) {
    if (parent === 0) {
      if (!root) throw new Error("the entry script did not call createApp(…).mount()");
      const v = { props: root.props ?? {}, looks: null, varies: false };
      return openComponent(root.type, v, { now: {}, vary: false }, null, "/", root.app);
    }
    const scope = scopes.get(parent);
    if (!scope || scope.dead) return null;
    const at = scope.block.s[site];
    if (at.w) return scope.locals[0].open(scope);
    return owned(scope, () => {
      if (at.c) {
        const type = component(scope.inst, at.c(...args(scope)));
        return type && openSite(scope, at, type, `${scope.path}/${at.n}`);
      }
      const made = siteScope(scope, at, key);
      if (!made) return null;
      made.slot = at.i ?? at.l;
      if (scope.alive?.has(at.i)) made.number = scope.shown.get(at.i).number;
      return openScope(made);
    });
  },
  mounted(id) {
    const scope = scopes.get(id);
    const inst = scope?.shows;
    if (!inst) return;
    if (!inst.isMounted) {
      inst.isMounted = true;
      hooks(inst.m);
      if ((inst.a || inst.da) && isKept(scope)) activate(inst, true);
    }
    if (!inst.parent) reloaded();
  },
  close(id) {
    const scope = scopes.get(id);
    if (!scope) return;
    kill(scope);
    for (const child of [...scope.children]) this.close(child.id);
    forget(scope);
    remove(scope);
    if (scope.component) gone(scope.component);
  },
  event(id, handler, payload, keys) {
    const scope = scopes.get(id);
    if (scope && !scope.dead) withKeys(keys, () => heard(scope, handler, payload));
  },
  ticked,
  settle,
  timer: due,
};
