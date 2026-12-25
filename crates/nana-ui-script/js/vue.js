// `import … from "vue"`: Vue's own runtime without its DOM layer. Only
// `createApp().mount()` is ours, as it is `@vue/runtime-dom`'s in a browser.
export * from "@vue/runtime-core";
import { createRenderer, getCurrentInstance } from "@vue/runtime-core";
import { mountRoot, nextTick } from "./runtime.js";

export { nextTick };

export function useCssModule(name = "$style") {
  return getCurrentInstance()?.type.__cssModules?.[name] ?? {};
}

let renderer;

export function createApp(component, props) {
  renderer ??= createRenderer({});
  const app = renderer.createApp(component, props);
  app.mount = () => mountRoot(app, component, props);
  return app;
}
