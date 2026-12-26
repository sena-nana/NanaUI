<script setup lang="ts">
import { ref } from "vue";
import Base from "./Base.vue";

const base = ref<InstanceType<typeof Base> | null>(null);
defineExpose({ base });
</script>

<template>
  <Base ref="base" class="active"><template #icon><slot name="icon" /></template></Base>
</template>

<style>
.active { padding: 5px; }
</style>
