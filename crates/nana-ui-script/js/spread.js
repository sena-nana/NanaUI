// What an element is given besides its own bindings: by `v-bind="object"` and,
// a component's root, by whoever shows the component.
import { mergeProps, normalizeClass, toRaw } from "@vue/runtime-core";
import { hyphenate, isOn, plain, snake, styleOf } from "./outbox.js";

const isAttrs = (inst, part) => toRaw(part) === toRaw(inst.attrs);

/**
 * `parts` in order as one object, and after them, for a component's root,
 * what the component was given and does not declare. A class is of the
 * template it is written in, so those stay apart: of each `[template, text,
 * names]`, where `names` are those the text may have. `true`: it is always
 * the same; `null`: any. `names`: those of a class in the last of `parts`.
 */
export function merged(scope, parts, root, names = null) {
  const { inst } = scope;
  const all = parts ? [...parts] : [];
  if (root && inst.inheritAttrs !== false && !all.some((part) => isAttrs(inst, part))) all.push(inst.attrs);
  const looks = [];
  for (const part of all) {
    if (isAttrs(inst, part)) looks.push(...(inst.looks?.value ?? []));
    else if (part?.class !== undefined) looks.push([scope.template, normalizeClass(part.class), names]);
  }
  return { props: mergeProps(...all), looks };
}

/** All of `looks` as one text and its names, for the template it is read in. */
function together(looks) {
  const text = looks.map(([, one]) => one).join(" ");
  if (looks.every(([, , names]) => names === true)) return [text, true];
  if (looks.some(([, , names]) => names === null)) return [text, null];
  return [text, looks.flatMap(([, one, names]) => (names === true ? one.split(" ") : names))];
}

/** The value of a `spread` slot, and the listeners it stands for. */
export function given(scope, parts, slot, [, root]) {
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
      const listeners = (scope.listeners ??= []);
      let at = listeners.findIndex(([of, other]) => of === slot && other === name);
      if (at < 0) at = listeners.push([slot, name]) - 1;
      const event = name.slice(2).replace(/(.)Once$/, "$1");
      events.push([snake(event[0].toLowerCase() + event.slice(1)), scope.block.h.length + at]);
    }
  }
  const out = { a: attrs, o: events };
  if (looks.length) {
    // In its own template a class given from outside means something too.
    out.k = [[scope.template, ...together(looks)], ...looks.filter(([of]) => of !== scope.template)];
  }
  if (style) out.y = style;
  if (root && inst.shown) out.v = inst.shown.value;
  // What it is made of can change, and then the element is built again.
  if (parts || inst.varies) {
    const names = [...Object.keys(attrs), "", ...events.map(([name]) => name), "", ...(out.k ?? []).map(([of, text, only]) => `${of} ${only === true ? text : only}`)];
    out.s = [...names, style ? "style" : "", "v" in out].join("\n");
  }
  return { out, on };
}
