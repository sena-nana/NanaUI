<script setup lang="ts">
import { inject, onMounted, onUnmounted } from "vue";

defineProps<{ label: string; loud?: boolean }>();
const unit = inject<string>("unit");
const say = inject<(line: string) => void>("say")!;
onMounted(() => say("badge mounted"));
onUnmounted(() => say("badge gone"));
</script>

<template>
  <Text key="badge">{{ label }}{{ unit }}{{ loud }}</Text>
</template>
