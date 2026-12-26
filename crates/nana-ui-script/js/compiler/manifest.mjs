// What nana-ui-script-build is told of the templates.
import { classesIn, snake } from "./names.mjs";

/** A component's part of the manifest. */
export function looks({ styles, template, scripts }, { inline, used, motions }) {
  const css = styles.map(({ content }) => content).join("\n");
  const named = [template?.content ?? "", ...scripts].join("\n");
  const moves = [...motions].map((name) => new RegExp(`^${name}-(enter|leave|move)`));
  return {
    css,
    line: styles[0]?.line ?? 0,
    classes: classesIn(css).filter((name) => named.includes(name) || moves.some((one) => one.test(name))),
    inline: [...new Set(inline)].sort(),
    controls: used,
  };
}

/**
 * What an element may be given besides its own attributes. `parent`, for the
 * root of a component: whatever some component is given. `object`, for one
 * with `v-bind="object"`: that, and every name there is in scripts, since an
 * object's own are not known. No control is linked for them; those in use
 * have a few more attributes. A name that comes from data alone is in
 * neither, and a debug build says so when it comes (`AttrOf` in bind.rs).
 */
export function givenBy(templates, computed) {
  const all = (kind) => templates.flatMap(({ given }) => [...given[kind]]);
  const parent = { attrs: new Set(all("attrs")), events: new Set(all("events")) };
  const object = { attrs: new Set(parent.attrs), events: new Set(parent.events) };
  for (const name of computed.spread ? [...computed.keys, ...computed.words] : []) {
    if (!/^[a-z][\w-]*$/i.test(name)) continue;
    const event = /^on-?([A-Za-z].*)$/.exec(name);
    if (event) object.events.add(snake(event[1][0].toLowerCase() + event[1].slice(1)));
    object.attrs.add(snake(name));
    // `@[name]` and the keys of `v-on="{ … }"`.
    object.events.add(snake(name));
  }
  const sorted = ({ attrs, events }) => ({ attrs: [...attrs].sort(), events: [...events].sort() });
  // A component may pass on what an object gives it.
  return { parent: sorted(computed.passed ? object : parent), object: sorted(object) };
}
