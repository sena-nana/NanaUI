<script setup lang="ts">
import { computed, onUpdated, ref } from "vue";

const user = ref<{ name: string } | null>({ name: "ann" });
const name = computed(() => user.value!.name.toUpperCase());
const other = ref(0);
const hook = ref(false);
onUpdated(() => {
  if (hook.value) throw new Error("hook broke");
});
const list = ref<{ scrollTo(x: number, y: number): void } | null>(null);
const last = ref<{ scrollIntoView(): void } | null>(null);
</script>

<template>
  <Column>
    <Text>{{ name }}</Text>
    <Text>{{ user!.name.length }}</Text>
    <Text>other {{ other }}</Text>
    <Button @click="(user = null), other++">null</Button>
    <Button @click="(user = { name: 'bob' }), other++">bob</Button>
    <Button @click="(hook = true), other++">hook</Button>
    <ScrollView ref="list" style="height: 60px">
      <Column>
        <Text v-for="n in 9" :key="n" style="height: 20px">line {{ n }}</Text>
        <Text ref="last" style="height: 20px">last</Text>
      </Column>
    </ScrollView>
    <Button @click="last!.scrollIntoView()">down</Button>
    <Button @click="list!.scrollTo(0, 30)">thirty</Button>
  </Column>
</template>
