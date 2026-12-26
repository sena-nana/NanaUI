import { createApp } from "vue";
import Parts from "./Parts.vue";

createApp(Parts).provide("unit", "件").mount();
