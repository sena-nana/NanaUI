<script setup lang="ts">
import { computed, shallowRef, useSlots } from "vue";
import Caught from "./Caught.vue";

defineOptions({ inheritAttrs: false });
const slots = useSlots();
const own = shallowRef<unknown[]>([]);
// Every error that stands, as text: those of Rust components too.
const told = shallowRef<string[]>([]);
const round = shallowRef(0);
const text = (error: unknown) => (error instanceof Error ? error.message : String(error));
const errors = computed(() => told.value.map((one) => own.value.find((error) => text(error) === one) ?? new Error(one)));

/** An error in the content; one in the fallback is for who is above. */
function take(error: unknown) {
  // Without something to show instead, the error goes on.
  if (!slots.fallback) return false;
  // What failed stays until `reset`, and may fail the same way again.
  if (!own.value.some((one) => text(one) === text(error))) own.value = [...own.value, error];
  return true;
}

/** Show the content again, made anew. */
function reset() {
  own.value = [];
  told.value = [];
  round.value += 1;
}
</script>

<template>
  <nana:error-boundary :errors="own.map(text)" @change="told = $event">
    <Caught :key="round" :take="take"><slot /></Caught>
    <template #fallback><slot name="fallback" :errors="errors" :reset="reset" /></template>
  </nana:error-boundary>
</template>
