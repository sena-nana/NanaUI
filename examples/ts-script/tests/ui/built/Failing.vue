<script setup lang="ts">
import { ref } from "vue";
import Fails from "./Fails.vue";

const script = ref(false);
const rust = ref(false);
const players = ref([{ name: "a", points: 1 }, { name: "b", points: 2 }]);
</script>

<template>
  <Column>
    <ErrorBoundary>
      <Fails :broken="script" />
      <Risky :broken="rust" />
      <template #fallback="{ errors, reset }">
        <Text>failed: {{ errors.map((error) => error.message).join(", ") }}</Text>
        <Button @click="(script = rust = false), reset()">again</Button>
      </template>
    </ErrorBoundary>
    <Button @click="script = true">script</Button>
    <Button @click="rust = true">rust</Button>
    <Roster :players="players">
      <template #row="{ name, points }"><Text>{{ name }} has {{ points }} of {{ players.length }}</Text></template>
    </Roster>
    <Button @click="players = [...players, { name: 'c', points: 3 }]">join</Button>
  </Column>
</template>
