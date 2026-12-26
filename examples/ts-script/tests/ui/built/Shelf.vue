<script setup lang="ts">
import { defineAsyncComponent, ref, shallowRef } from "vue";
import Kept from "./Kept.vue";
import Later from "./Later.vue";
import Other from "./Other.vue";

const Loaded = defineAsyncComponent(() => Promise.resolve(Kept));
const which = shallowRef<unknown>(Loaded);
const open = ref<any>(false);
const outer = ref(true);
</script>

<template>
  <Column>
    <KeepAlive include="Kept">
      <component :is="which" name="async" />
    </KeepAlive>
    <Button @click="which = which === Loaded ? Other : Loaded">switch</Button>
    <KeepAlive>
      <Later v-if="outer" />
    </KeepAlive>
    <Button @click="outer = !outer">outer</Button>
    <Teleport :to="open"><Text>lost</Text></Teleport>
  </Column>
</template>
