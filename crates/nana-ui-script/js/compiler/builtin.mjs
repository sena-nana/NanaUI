// The components that come with this compiler, in `builtin/`.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { runtime, sfc } from "./app.mjs";
import { nameOf } from "./expressions.mjs";

export const BUILTIN = ["Teleport", "Suspense", "ErrorBoundary"];

export const fileOf = (name) => join(runtime, "builtin", `${name}.vue`);
export const isBuiltin = (path) => dirname(path) === join(runtime, "builtin");

const declarations = new Map();
/** The props (and whether each is required), events and slots that the
 * component `name` declares. */
export function declared(name) {
  if (declarations.has(name)) return declarations.get(name);
  const { descriptor } = sfc.parse(readFileSync(fileOf(name), "utf8"));
  // Only a development build says what is required.
  const { content } = sfc.compileScript(descriptor, { id: name, isProd: false });
  const { program } = sfc.babelParse(content, { sourceType: "module", plugins: ["typescript"] });
  const made = program.body.find(({ type }) => type === "ExportDefaultDeclaration").declaration;
  const options = made.arguments[0].properties;
  const option = (wanted) => options.find((one) => one.key && nameOf(one) === wanted)?.value;
  const required = ({ value }) => value.properties.some((one) => nameOf(one) === "required" && one.value.value);
  const slots = [];
  const walk = (node) => {
    if (node.tag === "slot") slots.push(node.props.find((prop) => prop.name === "name")?.value.content ?? "default");
    node.children?.forEach?.(walk);
  };
  walk(descriptor.template.ast);
  const found = {
    props: new Map(option("props")?.properties.map((prop) => [nameOf(prop), required(prop)])),
    emits: option("emits")?.elements.map(({ value }) => value) ?? [],
    slots,
  };
  declarations.set(name, found);
  return found;
}
