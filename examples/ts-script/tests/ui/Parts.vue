<script setup lang="ts">
import { nextTick, provide, reactive, ref, shallowRef, watch } from "vue";
import { invoke } from "@nanaui/script";
import Panel from "./Panel.vue";
import Stepper from "./Stepper.vue";
import Badge from "./Badge.vue";
import Widgets from "./Widgets.vue";
import Styles from "./Styles.vue";
import Data from "./Data.vue";

const log = ref<string[]>([]);
const say = (line: string) => log.value.push(line);
provide("say", say);

const count = ref(1);
const widgets = ref(false);
const styles = ref(false);
const data = ref(false);
const user = ref<{ name: string } | null>({ name: "Nana" });
const items = reactive([{ id: "a" }, { id: "b" }]);
const picked = shallowRef(Badge);
const choice = ref("x");
const hint = ref<string | undefined>();

watch(count, async (now) => {
  await nextTick();
  say(`count ${now}`);
});

async function fail() {
  try {
    await invoke("missing");
  } catch (error) {
    say((error as Error).message);
  }
}
function later() {
  setTimeout(() => say("later"), 5);
}
function spin() {
  for (;;);
}
function crash() {
  throw new Error("on purpose");
}
</script>

<template>
  <Column key="parts" :gap="4">
    <Stepper v-model="count" :max="3" />
    <Text key="count">{{ count }}</Text>
    <Text v-if="user" key="user">{{ user.name.toUpperCase() }}</Text>
    <Text v-else key="nobody">nobody</Text>
    <Panel title="标题">
      <template #header="{ title }"><Text key="header">{{ title }}!</Text></template>
      <Text v-for="(item, index) in items" :key="item.id">{{ index }}:{{ item.id }}</Text>
    </Panel>
    <component :is="picked" label="动态" />
    <Select key="select" :options="[{ value: 'x', label: '甲' }, { value: 'y' }]" v-model="choice" label="选项" />
    <TextInput key="hint" :label="hint" :disabled="!!hint" />
    <Button key="leave" @click="user = null">离开</Button>
    <Button key="swap" @click="items.reverse()">交换</Button>
    <Button key="hinted" @click="hint = '提示'">提示</Button>
    <Button key="fail" @click="fail">失败</Button>
    <Button key="later" @click="later">稍后</Button>
    <Button key="spin" @click="spin">死循环</Button>
    <Button key="crash" @click="crash">抛错</Button>
    <Widgets v-if="widgets" />
    <Button key="open" @click="widgets = true">组件</Button>
    <Styles v-if="styles" />
    <Button key="style" @click="styles = true">样式</Button>
    <Data v-if="data" />
    <Button key="fields" @click="data = true">数据</Button>
    <Text key="log">{{ log.join("|") }}</Text>
  </Column>
</template>
