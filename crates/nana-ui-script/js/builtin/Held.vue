<script setup lang="ts">
import { provide } from "vue";

const props = defineProps<{ hold: () => () => void }>();
provide("nana:suspense", props.hold);
</script>

<template>
  <slot />
</template>
