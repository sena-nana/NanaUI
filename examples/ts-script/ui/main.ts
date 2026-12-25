import { createApp } from "vue";
import { createPinia } from "pinia";
import App from "./App.vue";

createApp(App, { userId: "u1" }).use(createPinia()).mount();
