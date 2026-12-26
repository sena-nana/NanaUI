<script setup lang="ts">
import { computed, watchEffect } from "vue";

defineOptions({ inheritAttrs: false });
// `defer`: the content moves whenever its target comes, with it or without.
const props = defineProps<{ to: unknown; disabled?: boolean; defer?: boolean }>();
const node = computed(() => (props.to as { node?: [number, number] } | null | undefined)?.node);
// A string is an element the page has without a ref: only the page itself.
const target = computed(() => {
  if (props.disabled) return null;
  return node.value ? { node: node.value } : props.to === "body" ? "body" : null;
});
watchEffect(() => {
  const { to } = props;
  if (to === null || to === undefined || to === "body" || node.value) return;
  const what = typeof to === "string" ? JSON.stringify(to) : "what it was given";
  console.error(`<Teleport> goes to "body" or to the template ref of an element, not to ${what}`);
});
</script>

<template>
  <nana:teleport :to="target"><slot /></nana:teleport>
</template>
