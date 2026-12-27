// Names in templates, scripts and Rust.

export const snake = (name) => name.replace(/[-:]/g, "_").replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
export const camelize = (name) => name.replace(/-(\w)/g, (_, c) => c.toUpperCase());
export const pascal = (name) => name.replace(/(^|-)(\w)/g, (_, __, c) => c.toUpperCase());

export const hyphenate = (name) => name.replace(/\B([A-Z])/g, "-$1").toLowerCase();

export const words = (text) => text.split(/\s+/).filter(Boolean);

/** The classes that a stylesheet names. */
export const classesIn = (css) => [...new Set([...css.matchAll(/\.(-?[_a-zA-Z][\w-]*)/g)].map((m) => m[1]))];

/** What is wrong with the application, and where. */
export class CompileError extends Error {}
