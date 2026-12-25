<script lang="ts">
let renderQueue = Promise.resolve();
let diagramCounter = 0;
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useData } from "vitepress";

const props = defineProps<{
  code: string;
  encoded?: boolean;
}>();

const { isDark } = useData();
const source = computed(() =>
  props.encoded ? decodeURIComponent(props.code) : props.code,
);

const target = ref<HTMLElement>();
const rendered = ref(false);
const failed = ref(false);
let renderSequence = 0;
let disposed = false;

async function renderDiagram() {
  const sequence = ++renderSequence;
  failed.value = false;

  try {
    await nextTick();
    const code = source.value;
    const dark = isDark.value;
    const job = renderQueue.then(async () => {
      const mermaid = (await import("mermaid")).default;
      mermaid.initialize({
        startOnLoad: false,
        securityLevel: "strict",
        theme: dark ? "dark" : "default",
        themeVariables: {
          fontFamily:
            'Inter, "Noto Sans SC", "Noto Sans CJK SC", system-ui, sans-serif',
        },
        flowchart: { htmlLabels: true, useMaxWidth: false },
        sequence: { useMaxWidth: false },
      });
      await mermaid.parse(code);
      return mermaid.render(`nanaui-mermaid-${++diagramCounter}`, code);
    });
    renderQueue = job.then(
      () => undefined,
      () => undefined,
    );
    const { svg } = await job;
    if (disposed || sequence !== renderSequence || !target.value) return;
    target.value.innerHTML = svg;
    rendered.value = true;
  } catch {
    if (disposed || sequence !== renderSequence) return;
    rendered.value = false;
    failed.value = true;
  }
}

onMounted(renderDiagram);
watch([source, isDark], renderDiagram);
onBeforeUnmount(() => {
  disposed = true;
  renderSequence += 1;
});
</script>

<template>
  <div
    class="mermaid-diagram"
    :class="{ 'mermaid-diagram--failed': failed }"
    role="img"
    :aria-label="failed ? 'Mermaid diagram source' : 'Mermaid diagram'"
  >
    <pre v-if="!rendered" class="mermaid-source">{{ source }}</pre>
    <div v-show="rendered" ref="target" class="mermaid-output" />
  </div>
</template>
