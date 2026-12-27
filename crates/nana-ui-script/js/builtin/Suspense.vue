<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, provide, ref } from "vue";
import Held from "./Held.vue";

defineOptions({ inheritAttrs: false });
const emit = defineEmits<{ pending: []; fallback: []; resolve: [] }>();
const pending = ref(false);
let held = 0;
let resolved = false;
function check() {
  if (resolved || held) return;
  resolved = true;
  pending.value = false;
  emit("resolve");
}
// Read by `hold` of components.js. What starts to load once the content was
// shown does not hide it again.
function hold() {
  if (resolved) return () => {};
  if (!held++ && !pending.value) {
    pending.value = true;
    emit("pending");
    emit("fallback");
  }
  return () => {
    held -= 1;
    check();
  };
}
// Nobody waits for what is in the fallback.
provide("nana:suspense", null);
// All of the content is there by then, what a `v-if` in it shows included.
onMounted(() => nextTick(check));
onBeforeUnmount(() => (resolved = true));
</script>

<template>
  <nana:suspense :pending="pending">
    <Held :hold="hold"><slot /></Held>
    <template #fallback><slot name="fallback" /></template>
  </nana:suspense>
</template>
