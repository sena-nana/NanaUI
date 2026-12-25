import DefaultTheme from "vitepress/theme";
import { h } from "vue";
import ApiStyleSwitch from "./ApiStyleSwitch.vue";
import Mermaid from "./Mermaid.vue";
import "./style.css";

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component("Mermaid", Mermaid);
  },
  Layout() {
    return h(DefaultTheme.Layout, null, {
      "sidebar-nav-before": () => h(ApiStyleSwitch),
    });
  },
};
