<script setup lang="ts">
import { onMounted, provide, ref } from "vue";

defineOptions({ inheritAttrs: false });
defineProps<{ timeout?: number | string; suspensible?: boolean }>();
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
provide("nana:suspense", () => {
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
});
onMounted(check);
</script>

<template>
  <nana:suspense :pending="pending">
    <slot />
    <template #fallback><slot name="fallback" /></template>
  </nana:suspense>
</template>
