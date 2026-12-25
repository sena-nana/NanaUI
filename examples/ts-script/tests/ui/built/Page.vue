<script setup lang="ts">
import { provide, shallowRef } from "vue";
import Alive from "./Alive.vue";
import Async from "./Async.vue";
import Edges from "./Edges.vue";
import Failing from "./Failing.vue";
import Moving from "./Moving.vue";

const pages = { Alive, Async, Edges, Failing, Moving };
const page = shallowRef<keyof typeof pages | null>(null);
const said = shallowRef<string[]>([]);
provide("say", (text: string) => (said.value = [...said.value, text]));
</script>

<template>
  <Column :gap="4">
    <Button v-for="(_, name) in pages" :key="name" @click="page = name">{{ name }}</Button>
    <Button @click="page = null">close</Button>
    <component :is="page && pages[page]" />
    <Text>{{ said.join("|") }}</Text>
  </Column>
</template>
