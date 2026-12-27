<script setup lang="ts">
import { provide, shallowRef } from "vue";
import Alive from "./Alive.vue";
import Async from "./Async.vue";
import Broken from "./Broken.vue";
import Caught from "./Caught.vue";
import Edges from "./Edges.vue";
import Failing from "./Failing.vue";
import Moving from "./Moving.vue";
import Shelf from "./Shelf.vue";
import Suspended from "./Suspended.vue";

const pages = { Alive, Async, Broken, Caught, Edges, Failing, Moving, Shelf, Suspended };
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
