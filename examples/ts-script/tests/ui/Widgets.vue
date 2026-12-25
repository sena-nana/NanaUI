<script setup lang="ts">
import { computed, reactive, ref } from "vue";

const player = reactive({ name: "Nana", points: 1 });
const open = ref(false);
const unit = ref<string | undefined>();
const stars = ref(3);
const picked = ref("");
const arrow = computed(() => (open.value ? "chevron-down" : "chevron-right"));
const wrong = ref("heart");
const shown = ref(true);
</script>

<template>
  <Column key="widgets">
    <Icon icon="search" :size="20" />
    <Icon :icon="wrong" />
    <IconButton :icon="arrow" label="展开" @click="open = !open" />
    <Button icon="settings">设置</Button>
    <Skeleton width="50%" :height="12" />
    <ScoreCard v-if="shown" key="card" :player="player" :unit="unit" @pick="picked = `${$event.name} ${$event.points}`">
      <template #header><Text>第 {{ player.points }} 局</Text></template>
      <Text>{{ picked || "未选" }}</Text>
    </ScoreCard>
    <ScoreCard :player="{ name: '乙', points: 9 }" unit="点" icon="search" note="！">说明</ScoreCard>
    <Rating v-model="stars" />
    <Text>{{ stars }} 星</Text>
    <Button @click="player.points++">得分</Button>
    <Button @click="unit = '局'">换单位</Button>
    <Button @click="wrong = 'herat'">写错图标</Button>
    <Button @click="player.points = -1">写错分数</Button>
    <Button @click="shown = false">收起卡片</Button>
  </Column>
</template>
