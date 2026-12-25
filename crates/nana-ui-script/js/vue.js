// `import … from "vue"`: Vue's own runtime without its DOM layer. Only
// `createApp().mount()` is ours, as it is `@vue/runtime-dom`'s in a browser.
export * from "@vue/runtime-core";
import { createRenderer, getCurrentInstance, handleError, onUnmounted, shallowRef } from "@vue/runtime-core";
import { ASYNC, hold } from "./components.js";
import { nextTick } from "./outbox.js";
import { mountRoot } from "./runtime.js";

export { nextTick };

export function useCssModule(name = "$style") {
  return getCurrentInstance()?.type.__cssModules?.[name] ?? {};
}

/** A component that is loaded when it is first shown. */
export function defineAsyncComponent(source) {
  const options = typeof source === "function" ? { loader: source } : source;
  const { loader, loadingComponent, errorComponent, delay = 200, timeout, suspensible = true, onError } = options;
  let asked = null;
  let loaded = null;
  let tries = 0;
  const load = () => {
    asked ??= loader()
      .catch((error) => {
        const failure = error instanceof Error ? error : new Error(String(error));
        asked = null;
        if (!onError) throw failure;
        return new Promise((resolve, reject) => {
          tries += 1;
          onError(failure, () => resolve(load()), () => reject(failure), tries);
        });
      })
      .then((found) => (loaded = found?.default ?? found));
    return asked;
  };
  return {
    name: "AsyncComponentWrapper",
    inheritAttrs: false,
    __nana: ASYNC,
    __asyncLoader: load,
    render: () => null,
    setup() {
      const show = (type, props) => ({ type, props });
      const shown = shallowRef(show(loaded));
      if (loaded) return { shown };
      const inst = getCurrentInstance();
      const release = suspensible ? hold(inst) : null;
      let over = false;
      const waits = [];
      const wait = (ms, then) => waits.push(setTimeout(() => over || then(), ms));
      const done = (next) => {
        if (over) return;
        over = true;
        waits.forEach(clearTimeout);
        if (next) shown.value = next;
        release?.();
      };
      const failed = (error) => {
        if (over) return;
        done(errorComponent && show(errorComponent, { error }));
        handleError(error, inst, 13, !errorComponent);
      };
      if (loadingComponent && !release) {
        if (delay) wait(delay, () => (shown.value = show(loadingComponent, {})));
        else shown.value = show(loadingComponent, {});
      }
      if (timeout !== undefined) wait(timeout, () => failed(new Error(`no async component after ${timeout} ms`)));
      load().then((type) => done(show(type)), failed);
      onUnmounted(() => done(null));
      return { shown };
    },
  };
}

let renderer;

export function createApp(component, props) {
  renderer ??= createRenderer({});
  const app = renderer.createApp(component, props);
  app.mount = () => mountRoot(app, component, props);
  return app;
}
