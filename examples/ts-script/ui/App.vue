<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import TodoItem from "./TodoItem.vue";
import { useTodos } from "./stores/todos";

const props = defineProps<{ userId: string }>();

const todos = useTodos();
const draft = ref("");
const selected = ref<number | null>(null);
const empty = computed(() => !draft.value.trim());

function add() {
  todos.add(draft.value);
  draft.value = "";
}

onMounted(() => todos.load(props.userId));
</script>

<template>
  <Column class="page">
    <Row class="bar">
      <TextInput v-model="draft" label="新待办" class="draft" placeholder="要做什么？" key="draft" @submit="add" />
      <Button :disabled="empty" key="add" @click="add">添加</Button>
    </Row>
    <TextInput v-model="todos.query" label="筛选" placeholder="筛选" key="query" />
    <Text v-if="todos.shown.length === 0" key="none">没有匹配的待办</Text>
    <Text v-else key="summary">共 {{ todos.shown.length }} 项，剩 {{ todos.left }} 项</Text>
    <Text v-if="selected !== null" key="selected">选中第 {{ selected }} 项</Text>
    <Virtual row-height="32" height="400">
      <TodoItem
        v-for="todo in todos.shown"
        :key="todo.id"
        :todo="todo"
        @select="selected = todo.id"
        @remove="todos.remove"
      />
    </Virtual>
  </Column>
</template>

<style scoped>
.page {
  gap: 12px;
  padding: 48px 16px 16px;
}
.bar {
  width: 100%;
  gap: 8px;
}
.draft {
  flex-grow: 1;
  width: 0;
}
</style>
