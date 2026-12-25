<script setup lang="ts">
import { computed, ref, shallowRef } from "vue";
import type {
  BreadcrumbItem,
  MediaTransportEvent,
  RangeTick,
  Size,
  SizePreset,
  ThumbnailPick,
  TooltipConfig,
  TreeNode,
  TreeSelectionRequested,
} from "../../dist/controls";

// Rust values as a page writes them: objects, words and arrays.
const nodes = shallowRef<TreeNode[]>([
  { id: "src", label: "源码", icon: "folder", expanded: true, children: [{ id: "a" }, { id: "b", disabled: true }] },
  { id: "empty", children: [] },
]);
const picked = ref<string | string[] | null>("a");
const path = ref<BreadcrumbItem[]>(["首页", { label: "文档", interactive: true }, "本页"]);
const color = ref("#336699");
const size = ref<Size>([640, 480]);
const presets: SizePreset[] = [[512, 512], { value: [1920, 1080], label: "全高清" }];
const ticks: RangeTick[] = [0.5, { value: 1, shape: "dot", color: "#ff0000", tone: "accent" }];
const tip: TooltipConfig = { placement: "top", delayMs: 0 };
const dark = ref(false);
const row = computed(() => (dark.value ? "active" : "ancestor-active"));

const said = ref<string[]>([]);
const say = (what: unknown) => said.value.push(typeof what === "string" ? what : JSON.stringify(what));
function select(event: TreeSelectionRequested) {
  say(event);
  picked.value = event.toggle ? [event.id] : event.id;
}
function act(event: MediaTransportEvent) {
  say(event.type === "seek" ? `seek ${event.position}` : event.type);
}
function pick(event: ThumbnailPick) {
  say(event.type === "press" ? `${event.x},${event.y} ${event.shiftKey}` : event.type);
}
</script>

<template>
  <Column key="data">
    <TreeView :nodes="nodes" :selection="picked" label="文件" @select="select" />
    <Breadcrumb :items="path" @select="say(`path ${$event.index}`)" />
    <ColorField :value="color" inline label="颜色" @change="color = $event.value; say($event.value)" />
    <SizeField :value="size" :presets="presets" @change="size = $event.value; say($event)" />
    <Slider :min="0" :max="2" :step="0.1" :ticks="ticks" label="滑块" />
    <Tooltip label="提示" :config="tip" />
    <ActionMenuItem label="深色" :mark="{ check: dark }" @click="dark = !dark" />
    <Card accessible-role="region" accessible-name="卡片" />
    <OverlayHost @overlay-change="say($event)" @overlay-closing="say('closing')">
      <Dialog title="对话框" initial-focus="surface" :close-policy="{ closeOnOutside: false }" />
    </OverlayHost>
    <Panel label="面板" edge="left" :resize-bounds="[100, 400]" @resize="say($event)" />
    <SettingsGroup hint-placement="help">
      <SettingsCard title="设置" hint-placement="below" />
    </SettingsGroup>
    <SidebarRow label="行" :state="row" tone="warning" />
    <MediaTransportBar :duration="60" :markers="[10, { value: 20, label: '副歌' }]" @action="act" />
    <Video resource="clip" :media-time="{ inPoint: 4, rate: 0.5, outPoint: 9 }" />
    <Thumbnail resource="cover" pickable @pick="pick" />
    <GpuView :slot-id="7" mode="standalone" :palette="{ accent: 'rgb(255 0 0)' }" />
    <Button @click="picked = null">清空</Button>
    <Button @click="nodes = [{ id: 'new' }]">换树</Button>
    <Button @click="color = 'reddish'">写错颜色</Button>
    <Text key="said">听到{{ said.join("|") }}</Text>
  </Column>
</template>
