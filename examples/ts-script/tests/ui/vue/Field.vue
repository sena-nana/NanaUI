<script setup lang="ts">
import { ref } from "vue";

const typed = ref(0);
const reset = () => (typed.value = 0);
defineExpose({ typed, reset });
</script>

<template>
  <Button @click="typed++">field {{ typed }}</Button>
</template>
