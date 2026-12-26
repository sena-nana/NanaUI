<script setup lang="ts">
import { onErrorCaptured } from "vue";
import Content from "./Content.vue";

// Whether the error was taken.
const props = defineProps<{ take: (error: unknown) => boolean }>();
onErrorCaptured((error) => !props.take(error));
</script>

<template>
  <Content><slot /></Content>
</template>
