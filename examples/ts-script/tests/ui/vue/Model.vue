<script setup lang="ts">
const [model, modifiers] = defineModel<string, "trim" | "upper">({
  set: (value) => (modifiers.upper ? value.toUpperCase() : value),
});
</script>

<template>
  <Button @click="model += 'a '">model</Button>
</template>
