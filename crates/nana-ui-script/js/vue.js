// `import … from "vue"`: Vue's own runtime without its DOM layer. Only
// `createApp().mount()` is ours, as it is `@vue/runtime-dom`'s in a browser.
export * from "@vue/runtime-core";
import { createRenderer } from "@vue/runtime-core";
import { mountRoot } from "./runtime.js";

let renderer;

export function createApp(component, props) {
  renderer ??= createRenderer({});
  const app = renderer.createApp(component, props);
  app.mount = () => mountRoot(app, component, props);
  return app;
}
