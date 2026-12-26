<script setup lang="ts">
const props = defineProps<{ broken: boolean }>();
const check = () => {
  if (props.broken) throw new Error("script broke");
  return "whole";
};
</script>

<template>
  <Text>{{ check() }}</Text>
</template>
