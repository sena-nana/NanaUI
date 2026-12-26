<script setup lang="ts">
import { inject, onBeforeUnmount, ref, shallowRef } from "vue";
import Base from "./Base.vue";
import Forward from "./Forward.vue";
import Kept from "./Kept.vue";

const say = inject<(text: string) => void>("say")!;
const user = shallowRef<any>({});
const items = shallowRef<any>(null);
const refs = ref<unknown[]>([]);
const forward = ref<any>(null);
const icon = ref(false);
const key = ref(1);
const listen = shallowRef<(() => void) | undefined>(undefined);
onBeforeUnmount(() => say(`edges leave ${forward.value !== null}`));
function order() {
  setTimeout(() => say("second"), 30);
  setTimeout(() => say("first"), 5);
}
</script>

<template>
  <Column>
    <Text v-if="user.profile.ok">secret</Text>
    <Text v-for="one in items.rows" :key="one" ref="refs">item {{ one }}</Text>
    <Kept v-if="true" :name="user.profile.name" />
    <Button @click="(user = { profile: { ok: false, name: 'ann' } }), say('assigned')">load</Button>
    <Button @click="items = { rows: [1, 2] }">rows</Button>
    <Text>{{ refs.length }} refs</Text>
    <Forward ref="forward"><template v-if="icon" #icon><Text>own icon</Text></template></Forward>
    <Button @click="icon = !icon">icon</Button>
    <Base @pick="listen" />
    <template v-if="key"><Kept name="anew" /></template>
    <template v-if="key" :key="key"><Kept name="keyed" /></template>
    <Button @click="key++">key</Button>
    <Text :value="'say &quot;hi&quot;'" />
    <Button @click="order">order</Button>
  </Column>
</template>
