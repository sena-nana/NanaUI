<template>
  <Column>
    <Button @click="run">check</Button>
    <Button @click="ask">ask</Button>
    <Button @click="thrown('handler')">handler</Button>
    <Button @click="later">timer</Button>
    <Button @click="lost">promise</Button>
    <Button @click="user = {}">template</Button>
    <Button @click="broken = true">setup</Button>
    <Text>{{ "名字：" + user.name!.first }}</Text>
    <Broken v-if="broken" />
  </Column>
</template>

<script setup lang="ts">
import { ref } from "vue";
import Broken from "./Broken.vue";
import { all } from "./checks";
import { thrown } from "./faults";

const user = ref<{ name?: { first: string } }>({ name: { first: "a" } });
const broken = ref(false);

async function run() {
  await all();
  console.info("checked");
}
async function ask() {
  try {
    await fetch("https://api.test/echo");
  } catch (error) {
    console.info(`${error}`);
  }
}
const later = () => void setTimeout(() => thrown("timer"), 0);
const lost = () => {
  void Promise.resolve().then(() => thrown("promise"));
};
</script>
