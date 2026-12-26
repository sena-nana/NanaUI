<script setup lang="rust">
let todos = Todos::new();
let draft = signal(String::new());
let selected = signal(None::<u32>);
let add = move || {
    todos.add(&draft.get_untracked());
    draft.set(String::new());
};
on_mount(move |_| todos.load());
</script>

<template>
  <Column class="page">
    <Row class="bar">
      <TextInput key="draft" v-model="draft" label="新待办" class="draft" placeholder="要做什么？" @submit="move |_| add()" />
      <Button key="add" :disabled="draft.with(|d| d.trim().is_empty())" @activate="add">添加</Button>
    </Row>
    <TextInput key="query" v-model="todos.query" label="筛选" placeholder="筛选" />
    <Text v-if="todos.shown.with(Vec::is_empty)" key="none">没有匹配的待办</Text>
    <Text v-else key="summary">共 {{ todos.shown.with(Vec::len) }} 项，剩 {{ todos.left }} 项</Text>
    <Text v-if="selected.get().is_some()" key="selected">选中第 {{ selected.get().unwrap_or(0) }} 项</Text>
    <Virtual row-height="32" height="400">
      <Item
        v-for="todo in todos.shown"
        :key="todo.id"
        :todo="todo.clone()"
        @select="selected.set(Some(todo.id))"
        @remove="todos.remove(todo.id)"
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
