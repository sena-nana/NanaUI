<script setup lang="ts">
import { inject, onActivated, onBeforeUnmount, onDeactivated, onMounted, onUnmounted, ref } from "vue";

const props = defineProps<{ name: string }>();
const say = inject<(text: string) => void>("say")!;
const count = ref(0);
onMounted(() => say(`${props.name} mounted`));
onActivated(() => say(`${props.name} on`));
onDeactivated(() => say(`${props.name} off`));
onBeforeUnmount(() => say(`${props.name} leaves`));
onUnmounted(() => say(`${props.name} gone`));
</script>

<template>
  <Button @click="count++">{{ name }} {{ count }}</Button>
</template>
