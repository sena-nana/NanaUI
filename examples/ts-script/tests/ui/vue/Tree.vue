<script setup lang="ts">
defineProps<{ depth: number }>();
</script>

<template>
  <Column gap="1">
    <Text>level {{ depth }}</Text>
    <Tree v-if="depth > 1" :depth="depth - 1" />
  </Column>
</template>
