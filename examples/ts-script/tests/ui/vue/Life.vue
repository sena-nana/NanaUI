<script setup lang="ts">
import { onBeforeUpdate, onUpdated } from "vue";

const props = defineProps<{ value: number; say: (text: string) => void }>();
onBeforeUpdate(() => props.say(`before ${props.value}`));
onUpdated(() => props.say(`updated ${props.value}`));
</script>

<template><Text>life {{ value }}</Text></template>
