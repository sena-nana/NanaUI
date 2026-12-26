<script setup lang="ts">
import type { Todo } from "./stores/todos";

defineProps<{ todo: Todo }>();
const emit = defineEmits<{ select: []; remove: [id: number] }>();
</script>

<template>
  <Row class="item" :class="{ done: todo.done }">
    <Checkbox :label="todo.title" v-model="todo.done" />
    <Button kind="ghost" @click="emit('select')">查看</Button>
    <Button kind="ghost" @click="emit('remove', todo.id)">删除</Button>
  </Row>
</template>

<style scoped>
.item {
  gap: 8px;
  height: 32px;
  align-items: center;
}
.done {
  opacity: 0.5;
}
</style>
