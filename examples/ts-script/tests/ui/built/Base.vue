<script setup lang="ts">
import { inject, onBeforeUnmount, ref } from "vue";

const props = defineProps<{ on?: boolean }>();
const say = inject<(text: string) => void>("say")!;
const text = ref<unknown>(null);
let reads = 0;
const read = () => ++reads;
onBeforeUnmount(() => say(`base leaves ${text.value !== null}`));
defineEmits<{ pick: [] }>();
defineExpose({ reads: () => reads });
</script>

<template>
  <Column :class="{ active: props.on }">
    <Text ref="text">base</Text>
    <slot name="icon" :read="read()"><Text>default icon</Text></slot>
    <Button @click="$emit('pick')">pick</Button>
  </Column>
</template>

<style>
.active { margin: 9px; }
</style>
