<script setup lang="ts">
import { computed } from "vue";

const value = defineModel<number>({ required: true });
const { max = 10, step = 1 } = defineProps<{ max?: number; step?: number }>();
const full = computed(() => value.value >= max);
</script>

<template>
  <Button key="step" :disabled="full" @click="value += step">+{{ step }}</Button>
</template>
