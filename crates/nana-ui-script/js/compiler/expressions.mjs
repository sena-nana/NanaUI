// What an expression says without being run.
import { hyphenate, words } from "./names.mjs";

/** The name of a property or `null` for one that is computed. */
export const nameOf = ({ key, computed }) => (computed ? null : (key.name ?? (typeof key.value === "string" ? key.value : null)));

export const bareNode = (node) => {
  while (/^(TSAsExpression|TSSatisfiesExpression|TSNonNullExpression|ParenthesizedExpression)$/.test(node.type)) node = node.expression;
  return node;
};

/**
 * The properties of a `:style` whose names are all written in it, as
 * `[key node, name, value node]`. `null` when some come from elsewhere.
 */
export function styleObject(node) {
  node = bareNode(node);
  const all = (nodes) => {
    const parts = nodes.map(styleObject);
    return parts.includes(null) ? null : parts.flat();
  };
  switch (node.type) {
    case "ObjectExpression":
      if (!node.properties.every((p) => p.type === "ObjectProperty" && nameOf(p))) return null;
      return node.properties.map((p) => [p.key, hyphenate(nameOf(p)), bareNode(p.value)]);
    case "ArrayExpression":
      return node.elements.every(Boolean) ? all(node.elements) : null;
    case "ConditionalExpression":
      return all([node.consequent, node.alternate]);
    case "LogicalExpression":
      return node.operator === "&&" ? styleObject(node.right) : all([node.left, node.right]);
    default:
      return isNothing(node) ? [] : null;
  }
}

const isNothing = (node) =>
  /^(NullLiteral|BooleanLiteral)$/.test(node.type) || (node.type === "Identifier" && node.name === "undefined");

/** The names a `:class` may give, or `null` when some come from elsewhere. */
export function classNames(node) {
  node = bareNode(node);
  const all = (nodes) => {
    const parts = nodes.map(classNames);
    return parts.includes(null) ? null : parts.flat();
  };
  switch (node.type) {
    case "StringLiteral":
      return words(node.value);
    case "ObjectExpression":
      return node.properties.every((p) => p.key && nameOf(p)) ? node.properties.flatMap((p) => words(nameOf(p))) : null;
    case "ArrayExpression":
      return node.elements.every(Boolean) ? all(node.elements) : null;
    case "ConditionalExpression":
      return all([node.consequent, node.alternate]);
    case "LogicalExpression":
      return node.operator === "&&" ? classNames(node.right) : all([node.left, node.right]);
    default:
      return isNothing(node) ? [] : null;
  }
}

/** What an expression written as a literal is; `undefined` for others. */
export function literal(node) {
  if (!node) return undefined;
  node = bareNode(node);
  switch (node.type) {
    case "StringLiteral":
    case "NumericLiteral":
    case "BooleanLiteral":
      return node.value;
    case "UnaryExpression": {
      const value = node.operator === "-" ? literal(node.argument) : undefined;
      return typeof value === "number" ? -value : undefined;
    }
    case "ObjectExpression": {
      const fields = node.properties.map((p) => (p.type === "ObjectProperty" ? [nameOf(p), literal(p.value)] : []));
      return fields.some(([name, value]) => !name || value === undefined) ? undefined : Object.fromEntries(fields);
    }
    default:
      return undefined;
  }
}
