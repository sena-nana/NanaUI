<script setup lang="ts">
import { computed } from "vue";

defineOptions({ inheritAttrs: false });
const props = defineProps<{ to?: unknown; disabled?: boolean }>();
// A string is an element the page has without a ref: only the page itself.
const target = computed(() => {
  const { to, disabled } = props;
  if (disabled || to === null || to === undefined) return null;
  const node = (to as { node?: [number, number] }).node;
  if (node) return { node };
  if (to !== "body") console.error(`<Teleport> goes to "body" or to the template ref of an element, not to ${to}`);
  return to === "body" ? to : null;
});
</script>

<template>
  <nana:teleport :to="target"><slot /></nana:teleport>
</template>
