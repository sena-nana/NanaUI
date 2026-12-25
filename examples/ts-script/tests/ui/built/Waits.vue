<script setup lang="ts">
import { inject, onMounted, ref } from "vue";

const say = inject<(text: string) => void>("say")!;
onMounted(() => say("waits mounted"));
const got = ref(await new Promise<string>((resolve) => setTimeout(() => resolve("loaded"), 30)));
</script>

<template>
  <Text>{{ got }}</Text>
</template>
