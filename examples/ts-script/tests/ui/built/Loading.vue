<script setup lang="ts">
defineProps<{ error?: Error }>();
</script>

<template>
  <Text>{{ error ? error.message : "loading" }}</Text>
</template>
