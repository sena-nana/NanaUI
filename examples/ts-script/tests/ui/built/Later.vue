<script setup lang="ts">
import { ref } from "vue";
import Kept from "./Kept.vue";

const come = ref(false);
setTimeout(() => (come.value = true), 100);
</script>

<template>
  <Column><Kept v-if="come" name="late" /></Column>
</template>
