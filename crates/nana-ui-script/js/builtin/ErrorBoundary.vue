<script setup lang="ts">
import { computed, onErrorCaptured, shallowRef, useSlots } from "vue";

defineOptions({ inheritAttrs: false });
const slots = useSlots();
const own = shallowRef<unknown[]>([]);
// Every error that stands, as text: those of Rust components too.
const told = shallowRef<string[]>([]);
const round = shallowRef(0);
const text = (error: unknown) => (error instanceof Error ? error.message : String(error));
const errors = computed(() => told.value.map((one) => own.value.find((error) => text(error) === one) ?? new Error(one)));

onErrorCaptured((error) => {
  // Without something to show instead, the error goes on.
  if (!slots.fallback) return undefined;
  own.value = [...own.value, error];
  return false;
});

/** Show the content again, made anew. */
function reset() {
  own.value = [];
  told.value = [];
  round.value += 1;
}
</script>

<template>
  <nana:error-boundary :errors="own.map(text)" @change="told = $event">
    <slot :key="round" />
    <template #fallback><slot name="fallback" :errors="errors" :reset="reset" /></template>
  </nana:error-boundary>
</template>
