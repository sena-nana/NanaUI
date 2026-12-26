<script setup lang="ts">
defineProps<{ title?: string }>();
const names = ["left", "right"];
</script>

<template>
  <Column class="card" gap="2">
    <slot name="head"><Text>no head</Text></slot>
    <slot v-for="name in names" :key="name" :name="name" :who="name" v-bind="{ size: 3 }" />
    <slot />
  </Column>
</template>

<style>
.card { padding: 4px; }
.loud { padding: 9px; }
</style>
