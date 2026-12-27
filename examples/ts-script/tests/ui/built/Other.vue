<script setup lang="ts">
import Kept from "./Kept.vue";

defineProps<{ name: string }>();
</script>

<template>
  <Kept name="inner" />
</template>
