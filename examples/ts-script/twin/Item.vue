<script setup lang="rust">
use nana_ui::core::ButtonKind;

defineProps!(
    todo: Todo,
    on_select: impl Fn() + Send + 'static,
    on_remove: impl Fn() + Send + 'static,
);
</script>

<template>
  <Row class="item" class:done="todo.done.get()">
    <Checkbox :label="todo.title.to_string()" v-model="todo.done" />
    <Button :kind="ButtonKind::Ghost" @activate="on_select">查看</Button>
    <Button :kind="ButtonKind::Ghost" @activate="on_remove">删除</Button>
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
