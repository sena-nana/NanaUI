<script setup lang="ts">
import { ref } from "vue";
import Box from "./Box.vue";
import Fails from "./Fails.vue";

const bad = ref(false);
const times = ref(0);
const broken = (what: string) => {
  if (bad.value) throw new Error(`${what} broke`);
  return `${what} fine`;
};
const fail = (what: string) => {
  throw new Error(`${what} broke`);
};
</script>

<template>
  <Column>
    <ErrorBoundary>
      <Text>{{ broken("direct") }}</Text>
      <template #fallback="{ errors }"><Text>1 {{ errors.map((e) => e.message).join() }}</Text></template>
    </ErrorBoundary>
    <ErrorBoundary>
      <Box><Text>{{ broken("slot") }}</Text></Box>
      <template #fallback="{ errors }"><Text>2 {{ errors.map((e) => e.message).join() }}</Text></template>
    </ErrorBoundary>
    <ErrorBoundary>
      <Box><Button @click="fail('handler')">handler</Button></Box>
      <template #fallback="{ errors }"><Text>3 {{ errors.map((e) => e.message).join() }}</Text></template>
    </ErrorBoundary>
    <ErrorBoundary>
      <ErrorBoundary>
        <Text>{{ broken("inner") }}</Text>
        <template #fallback><Fails broken /></template>
      </ErrorBoundary>
      <template #fallback="{ errors }"><Text>4 {{ errors.map((e) => e.message).join() }}</Text></template>
    </ErrorBoundary>
    <ErrorBoundary>
      <Text>{{ times ? fail("again") : "once" }}</Text>
      <template #fallback="{ errors }"><Text>5 {{ errors.length }}</Text></template>
    </ErrorBoundary>
    <Button @click="bad = true">break</Button>
    <Button @click="times++">more</Button>
  </Column>
</template>
