<script setup lang="ts">
import { onUnmounted } from "vue";

defineProps<{ title: string }>();
onUnmounted(() => {});
</script>

<template>
  <Column key="panel">
    <slot name="header" :title="title" />
    <slot><Text>空</Text></slot>
    <slot name="footer"><Text key="footer">默认脚注</Text></slot>
  </Column>
</template>
