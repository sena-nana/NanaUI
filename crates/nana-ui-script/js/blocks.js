// Opening the blocks of a template: what its slots do, and what shows in them.
import { toRaw } from "@vue/runtime-core";
import { handle, setRef, typed } from "./events.js";
import { alive } from "./keep-alive.js";
import { commit, plain, report } from "./outbox.js";
import { BRANCHES } from "./protocol.js";
import { args, bind, kill, newScope, scopes, templateOf } from "./scopes.js";
import { given } from "./spread.js";

// ---- Slots of a block ----

/**
 * What a slot of a block does besides holding a value (`k` of a block):
 * `read` runs in the slot's effect and what it answers is compared, `take`
 * makes what Rust gets of it.
 */
const KINDS = {
  // Which branch of a `v-if`.
  branch: { read: (_scope, value) => value, take: (scope, slot, value) => choose(scope, slot, value, value) },
  // The same site for each `:key`.
  key: { read: (_scope, value) => value, take: (scope, slot, value) => choose(scope, slot, value, 1) },
  // The same site for each component of `:is`; none for none.
  is: { read: (_scope, value) => value, take: (scope, slot, value) => choose(scope, slot, value, value ? 1 : 0) },
  // What `<slot>` shows: the content given, or its own (`null`).
  outlet: {
    read: (scope, name) => contentOf(scope.inst, name),
    take: (scope, slot, content, [, named, own]) => {
      const shown = chosen(scope, slot, content, content || own ? 1 : 0);
      // Yes or no: it never changes, and Rust watches nothing.
      return named || contentVaries(scope.inst, scope.block.o[slot]) ? shown : shown > 0;
    },
  },
  list: { read: (_scope, value) => value, take: list },
  spread: {
    read: given,
    take: (scope, slot, value) => ((scope.handlers ??= new Map()).set(slot, value.on), value.out),
  },
  typed: { read: (_scope, value) => plain(value, 0), take: typed },
};
const VALUE = { read: (_scope, value) => plain(value, 0), take: (_scope, _slot, value) => value };

/** The `<slot>` that `content` only passes on, by name. */
const passedOn = ({ scope, block }) => templateOf(scope.template).blocks[block].f;

/** What `inst` is given for its slot `name`. Content that only passes on
 * a `<slot>` for which nothing is given has nothing to show. */
function contentOf(inst, name) {
  const content = inst.contents[name] ?? null;
  const on = content && passedOn(content);
  return on && !contentOf(content.scope.inst, on) ? null : content;
}

function contentVaries(inst, name) {
  if (inst.contentsVary) return true;
  const content = inst.contents[name];
  const on = content && passedOn(content);
  return Boolean(on) && contentVaries(content.scope.inst, on);
}

/** Read the slots of a new scope: what Rust builds the block with. */
export function openScope(scope) {
  const { block, inst } = scope;
  const values = block.e.map((read, slot) => {
    const extra = block.k?.[slot];
    // Most components are given nothing for their root.
    if (extra?.[0] === "spread" && !read && !mayBeGiven(inst)) return null;
    const kind = extra ? KINDS[extra[0]] : VALUE;
    try {
      const get = () => kind.read(scope, read?.(...args(scope)), slot, extra);
      const first = bind(scope, get, (value) => commit(scope.id, slot, kind.take(scope, slot, value, extra)));
      return kind.take(scope, slot, first, extra);
    } catch (error) {
      report(error, scope.host, 1);
      return null;
    }
  });
  block.r?.forEach((ref, at) => ref.c || setRef(scope, ref, handle(scope.id, at)));
  return [scope.id, scope.template, scope.index, values];
}

const mayBeGiven = (inst) => inst.varies || inst.shown || Object.keys(toRaw(inst.attrs)).length > 0;

const NOTHING = "nana:wait";
/** Templates that no component has. */
export const OWN = {
  // Nothing, and then what `open` of its local opens once `ready`.
  [NOTHING]: {
    blocks: [
      {
        e: [(_ctx, _cache, _props, _setup, _data, _options, locals) => (locals[0].ready() ? 1 : 0)],
        s: [{ i: 0, w: true }],
        k: { 0: ["branch"] },
        n: [{ t: "$if", v: 0, s: [0] }],
      },
    ],
  },
};

/** A scope that shows nothing until `ready()`, and then what `open` opens in it. */
export const waiting = (inst, host, parent, path, ready, open) =>
  newScope(inst, host, NOTHING, 0, [{ ready, open }], parent, path);

// ---- What shows ----

const drops = (scope, at) => scope.drops?.get(at) ?? 0;
const dropped = (scope, at) => (scope.drops ??= new Map()).set(at, drops(scope, at) + 1);

const rowId = (scope, slot, key) => {
  // Most lists have dropped nothing that is still in them.
  if (!scope.drops?.size) return key;
  const before = drops(scope, `${slot}:${key}`);
  return before ? `${key}\0${before}` : key;
};
/** The key a row was given, without the drops. */
export const rowKey = (id) => (typeof id === "string" ? id.split("\0")[0] : id);

/** The keys of a `v-for`; rows already open get their new item. */
function list(scope, slot, entries) {
  const rows = new Map();
  const keys = [];
  for (const [key, row] of entries) {
    const id = rowId(scope, slot, typeof key === "number" ? key : String(key));
    if (rows.has(id)) {
      if (process.env.NODE_ENV !== "production") {
        console.warn(`${scope.template}: two rows of a v-for have the key ${rowKey(id)}; only the first is shown`);
      }
      continue;
    }
    rows.set(id, row);
    keys.push(id);
  }
  (scope.rows ??= new Map()).set(slot, rows);
  for (const child of scope.children) {
    if (child.slot !== slot) continue;
    const row = rows.get(child.key);
    if (row) refill(child.row, row);
    else if (!child.dead) {
      dropped(scope, `${slot}:${rowKey(child.key)}`);
      kill(child);
    }
  }
  return keys;
}

/** Rust closed the row `child`: how often its key was dropped matters only
 * while the key is in the list. */
function forgetRow({ parent, slot, key }) {
  const at = `${slot}:${rowKey(key)}`;
  if (parent?.drops?.has(at) && !parent.rows.get(slot)?.has(rowId(parent, slot, rowKey(key)))) parent.drops.delete(at);
}

export function refill(ref, row) {
  if (row.some((part, at) => !Object.is(part, ref.value[at]))) ref.value = row;
}

const choose = (scope, slot, identity, index) =>
  (scope.block.c?.[slot] ? alive : chosen)(scope, slot, identity, index);

/**
 * The number of what `slot` shows now: `index`, 0 for nothing, and the
 * drops. What it showed as another `identity` stops, and Rust closes it.
 */
function chosen(scope, slot, identity, index) {
  const shown = (scope.shown ??= new Map());
  const before = shown.get(slot);
  if (before && !Object.is(before.identity, identity)) {
    for (const child of scope.children) {
      if (child.slot !== slot || child.dead) continue;
      kill(child);
      dropped(scope, slot);
    }
  }
  const number = index + drops(scope, slot) * BRANCHES;
  shown.set(slot, { identity, number });
  return number;
}

/** Rust closed `scope`. */
export function remove(scope) {
  if (scope.row) forgetRow(scope);
  scope.parent?.children.delete(scope);
  scopes.delete(scope.id);
}
