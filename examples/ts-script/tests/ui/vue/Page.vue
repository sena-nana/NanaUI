<script lang="ts">
import Tree from "./Tree.vue";

export default { components: { LocalTree: Tree } };
</script>

<script setup lang="ts">
import { nextTick, reactive, ref, shallowRef, useCssModule, useTemplateRef } from "vue";
import Card from "./Card.vue";
import Field from "./Field.vue";
import Wrap from "./Wrap.vue";
import Pass from "./Pass.vue";
import Model from "./Model.vue";
import Life from "./Life.vue";

const said = ref<string[]>([]);
const say = (text: string) => void said.value.push(text);

// Slots.
const where = ref("left");
const head = ref(false);
const given = ref(["right"]);

// What is given with objects and names.
const extra = reactive<Record<string, unknown>>({ disabled: true });
const key = ref("placeholder");
const event = ref("click");
const listeners = { click: () => say("object") };

// Fallthrough.
const label = ref("primary");
const shown = ref(true);

// Another element for another key or component.
const id = ref(1);
const which = shallowRef<unknown>(Field);

// Refs.
const field = ref<InstanceType<typeof Field> | null>(null);
const input = useTemplateRef<{ focus(): void; select(): void }>("input");
const rows = ref<unknown[]>([]);
const list = ref([1, 2, 3]);
const open = ref(false);
const own = ref<unknown>(null);
async function edit() {
  open.value = true;
  await nextTick();
  input.value!.select();
  say(`${!!input.value}`);
}

// Models.
const name = ref("n");
const amount = ref<number | string>(1);
const upper = ref<string | undefined>("b");

const frozen = ref(0);
const style = useCssModule();
</script>

<template>
  <ScrollView key="page">
  <Column :gap="4">
    <Card key="slots">
      <template v-if="head" #head><Text>head</Text></template>
      <template #[where]="{ who, size }"><Text>at {{ who }} {{ size }}</Text></template>
    </Card>
    <Card key="loop">
      <template v-for="(name, index) in given" #[name]="{ who }"><Text>{{ index }} for {{ who }}</Text></template>
    </Card>
    <Button key="move" @click="where = 'right'">move</Button>
    <Button key="head" @click="head = !head">head</Button>
    <Button key="both" @click="given = ['left', 'right']">both</Button>

    <Button key="object" v-bind="extra" v-on="listeners" @click="say('own')">object</Button>
    <Button key="enable" @click="delete extra.disabled">enable</Button>
    <TextInput key="named" label="named" :[key]="'hint'" />
    <Button key="rename" @click="key = 'accessible_description'">rename</Button>
    <Button key="event" @[event]="say('dynamic')">event</Button>
    <Button key="none" @click="event = ''">none</Button>

    <!-- @vue-expect-error What falls through is not declared. -->
    <Field key="fall" :kind="label" class="wide" :style="{ height: '30px' }" v-show="shown" @click="say('fell')" />
    <!-- @vue-expect-error What falls through is not declared. -->
    <Pass key="pass" kind="danger" class="wide" @click.once="say('through')" />
    <!-- @vue-expect-error What falls through is not declared. -->
    <Wrap key="wrap" kind="ghost" disabled />
    <Card key="loud" class="loud" />
    <Button key="hide" @click="shown = false">hide</Button>
    <Button key="plain" @click="label = 'subtle'">plain</Button>

    <Field :key="id" ref="field" />
    <Button key="next" @click="id++">next</Button>
    <component :is="which" key="is" />
    <Button key="other" @click="which = which === Field ? Tree : null">other</Button>
    <component is="GlobalField" key="global" />
    <LocalTree key="tree" :depth="2" />

    <Button key="reset" @click="say(`typed ${field!.typed}`), field!.reset()">reset</Button>
    <Button key="edit" @click="edit">edit</Button>
    <TextInput v-if="open" key="input" ref="input" label="edited" value="text" />
    <Button key="close" @click="open = false">close</Button>
    <Text v-for="one in list" :key="one" ref="rows">row {{ one }}</Text>
    <Button key="drop" @click="list.pop(), nextTick(() => say(`rows ${rows.length}`))">drop</Button>
    <Text :ref="(el) => (own = el)" key="own" v-text="`own ${!!own}`" />

    <TextInput key="trim" label="trim" v-model.trim="name" />
    <TextInput key="number" label="number" v-model.number="amount" />
    <Model key="model" v-model.trim.upper="upper" />
    <Text key="models">[{{ name }}] {{ typeof amount }} {{ amount }} [{{ upper }}]</Text>

    <Text key="once" v-once>once {{ frozen }}</Text>
    <Text key="memo" v-memo="[1]" v-cloak>memo {{ frozen }}</Text>
    <Button key="melt" @click="frozen++">melt</Button>
    <Life key="life" :value="frozen" :say="say" />
    <Text key="module" :class="$style.red">{{ style.red }}</Text>
    <Text key="said">{{ said.join("|") }}</Text>
  </Column>
  </ScrollView>
</template>

<style>
.wide { width: 222px; }
.loud { margin: 7px; }
</style>
<style module src="./red.css"></style>
