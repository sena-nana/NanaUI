<script setup lang="rust">
use reactive_sfc::rust_chip;
let pings = signal(0u32);
</script>

<template>
  <Column gap="6px">
    <Text key="pings">{{ pings }}</Text>
    <RustChip key="chip" :label='String::from("from-vue")' @ping="pings.update(|n| *n += 1)" />
  </Column>
</template>
