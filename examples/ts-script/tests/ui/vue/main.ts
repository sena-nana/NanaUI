import { createApp } from "vue";
import Page from "./Page.vue";
import Field from "./Field.vue";

createApp(Page).component("GlobalField", Field).mount();
