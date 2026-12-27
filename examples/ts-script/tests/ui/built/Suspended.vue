<script setup lang="ts">
import { inject, ref } from "vue";
import Box from "./Box.vue";
import Never from "./Never.vue";
import Waits from "./Waits.vue";

const say = inject<(text: string) => void>("say")!;
const show = ref(true);
</script>

<template>
  <Column>
    <Suspense @resolve="say('under is')">
      <component :is="Waits" />
      <template #fallback><Text>is waits</Text></template>
    </Suspense>
    <Suspense @resolve="say('under if')">
      <Box><Row v-if="show"><Box v-if="show"><Waits /></Box></Row></Box>
      <template #fallback><Text>if waits</Text></template>
    </Suspense>
    <Suspense @resolve="say('left')">
      <Column><Text>steady</Text><Never v-if="show" /></Column>
      <template #fallback><Text>never waits</Text></template>
    </Suspense>
    <Suspense @resolve="say('own')">
      <Text>nothing to wait for</Text>
      <template #fallback><Never /></template>
    </Suspense>
    <Suspense @resolve="say('fallback loads')">
      <Waits />
      <template #fallback><Never /><Text>still</Text></template>
    </Suspense>
    <Button @click="show = false">leave</Button>
  </Column>
</template>
