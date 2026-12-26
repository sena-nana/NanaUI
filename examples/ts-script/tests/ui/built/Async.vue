<script setup lang="ts">
import { defineAsyncComponent, inject, ref } from "vue";
import Late from "./Late.vue";
import Loading from "./Loading.vue";
import Waits from "./Waits.vue";

const say = inject<(text: string) => void>("say")!;
const later = <T,>(value: T, ms: number) => new Promise<T>((resolve) => setTimeout(() => resolve(value), ms));
const Lazy = defineAsyncComponent({ loader: () => later({ default: Late }, 40), loadingComponent: Loading, delay: 0 });
const Broken = defineAsyncComponent({
  loader: async () => Promise.reject(new Error("no such chunk")),
  errorComponent: Loading,
});
const name = ref("one");
const lazy = ref<{ late: boolean } | null>(null);
</script>

<template>
  <Column>
    <Suspense @pending="say('pending')" @resolve="say('resolved')">
      <Waits />
      <template #fallback><Text>waiting</Text></template>
    </Suspense>
    <Lazy ref="lazy" :name="name" @pick="say(`picked ${lazy?.late}`)"><Text>inside {{ name }}</Text></Lazy>
    <Button @click="name = 'two'">two</Button>
    <Broken />
  </Column>
</template>
