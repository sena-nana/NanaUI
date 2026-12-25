<script setup lang="ts">
const [model, modifiers] = defineModel<string>({
  set: (value) => (modifiers.upper ? value.toUpperCase() : value),
});
</script>

<template>
  <Button @click="model += 'a '">model</Button>
</template>
