<script setup lang="ts">
import { ref } from "vue";

const open = ref(false);
const rows = ref([1, 2, 3]);
const away = ref(true);
const place = ref<object | null>(null);
const placed = ref(false);
</script>

<template>
  <Column>
    <Transition name="pop"><Text v-if="open">popped</Text><Text v-else>folded</Text></Transition>
    <Transition name="slide-up" :duration="{ enter: 40, leave: 60 }"><Text v-if="open">slid</Text></Transition>
    <TransitionGroup tag="Column" :gap="7" :move="80"><Text v-for="row in rows" :key="row">row {{ row }}</Text></TransitionGroup>
    <Button @click="open = !open">open</Button>
    <Button @click="rows = [3, 1]">sort</Button>
    <Row ref="place"><Text>place</Text></Row>
    <Card><Teleport :to="placed ? place : 'body'" :disabled="!away"><Text>travels {{ rows.length }}</Text></Teleport></Card>
    <Button @click="away = !away">stay</Button>
    <Button @click="placed = true">put</Button>
  </Column>
</template>

<style>
.pop-enter-from, .pop-leave-to { opacity: 0.25; transform: translateY(10px); }
.pop-enter-active { transition: opacity 50ms ease-in, transform 70ms; }
.pop-leave-active { transition: opacity 30ms; }
</style>
