<script setup lang="ts">
import { ref, shallowRef } from "vue";
import Kept from "./Kept.vue";
import Other from "./Other.vue";

const which = shallowRef<unknown>(Kept);
const name = ref("kept");
const tab = ref(1);
const only = ref<string | RegExp>("Kept");
</script>

<template>
  <Column>
    <KeepAlive>
      <component :is="which" :name="name" />
    </KeepAlive>
    <Button @click="which = which === Kept ? Other : Kept">switch</Button>
    <Button @click="name = 'renamed'">rename</Button>
    <KeepAlive :max="2" :include="only">
      <Kept :key="tab" :name="`tab ${tab}`" />
    </KeepAlive>
    <Button @click="tab = 1">tab 1</Button>
    <Button @click="tab = 2">tab 2</Button>
    <Button @click="tab = 3">tab 3</Button>
    <Button @click="only = /^None$/">none</Button>
  </Column>
</template>
