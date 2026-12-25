<script setup lang="ts">
import Field from "./Field.vue";

defineOptions({ inheritAttrs: false });
</script>

<template>
  <Column gap="1">
    <Text>{{ Object.keys($attrs).join() }}</Text>
    <Field v-bind="$attrs" />
  </Column>
</template>
