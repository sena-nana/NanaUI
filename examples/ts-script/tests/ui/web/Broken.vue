<script setup lang="ts">
interface Deep {
  gone?: { value: string };
}
const deep = {} as Deep;
const text = deep.gone!.value;
</script>

<template>
  <Text>{{ text }}</Text>
</template>
