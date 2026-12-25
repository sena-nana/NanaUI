<script setup lang="rust">
defineProps!(path: Signal<::std::sync::Arc<str>>, depth: Signal<u16>);
</script>

<template>
  <Column>
    <PathText key="static-path" value="/var/log/nana.log" />
    <PathText key="dyn-path" :value="path" />
    <SidebarRow key="static-row" label="Workspace" depth="1" />
    <SidebarRow key="dyn-row" label="Nested" :depth="depth" />
  </Column>
</template>
