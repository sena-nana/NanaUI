// What a `:style` may hold.
import { sfc } from "./app.mjs";
import { nameOf } from "./expressions.mjs";
import { hyphenate } from "./names.mjs";

/** What `:style`s get from scripts: property names, and every string. */
export class Computed {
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
