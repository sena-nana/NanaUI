<script setup lang="ts">
import { computed, ref } from "vue";
import Stepper from "./Stepper.vue";
import { looks } from "./looks";

const width = ref<number | string | undefined>(50);
const open = ref(true);
const wide = ref(false);
const look = ref<keyof typeof looks>("calm");
const x = ref(4);
const step = ref(0);
const said = ref<string[]>([]);
const note = (line: string) => said.value.push(line);
// Known to the build by its names and strings, wherever they are.
const chip = computed(() => ({
  ...looks[look.value],
  fontSize: x.value + 10 + "px",
  zIndex: x.value,
}));
</script>

<template>
  <Column key="styles">
    <Row
      key="bar"
      class="bar"
      style="height: 8px"
      :class="{ wide }"
      :style="{ width: typeof width === 'number' ? width + '%' : width, opacity: x / 10, justifyContent: open ? 'flex-end' : undefined }"
    />
    <Row key="chip" :style="chip" />
    <Row key="list" :style="[{ gap: x, padding: '2px 4px' }, wide && { color: 'var(--nana-accent)', 'max-width': `calc(100% - ${x}px)` }]" />
    <Text key="moved" :style="`transform: translate(${x}px, 50%) scale(2); color: rgb(${x} 0 0 / 50%)`">动</Text>
    <Button key="half" @click="width = 25">四分之一</Button>
    <Button key="none" @click="width = undefined">不设</Button>
    <Button key="wrong" @click="width = '1px 2px'">写错</Button>
    <Button key="toggle" @click="open = !open; wide = !wide; look = 'loud'; x = 8">切换</Button>
    <Button key="once" @click.once="note('once')">一次</Button>
    <Button key="keys" @click.ctrl="note('ctrl')" @click.exact="note('exact')" @click.ctrl.shift.exact.stop="note('both')">按键</Button>
    <InteractiveCard key="outer" @click="note('outer')">
      <Button key="inner" @click.stop.once="note('inner')">里面</Button>
    </InteractiveCard>
    <Stepper v-model="step" :step="2" @update:model-value.once="note('stepped')" />
    <Text key="steps">step {{ step }}</Text>
    <Text key="said">{{ said.join(" ") }}</Text>
  </Column>
</template>

<style scoped>
.bar {
  width: 120px;
  opacity: 0.75;
}
.bar.wide {
  height: 20px;
  width: 200px;
}
</style>
