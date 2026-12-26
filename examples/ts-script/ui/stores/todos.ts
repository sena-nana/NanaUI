import { computed, ref } from "vue";
import { defineStore } from "pinia";
import { invoke } from "@nanaui/script";

export interface Todo {
  id: number;
  title: string;
  done: boolean;
}

export const useTodos = defineStore("todos", () => {
  const list = ref<Todo[]>([]);
  const query = ref("");
  const nextId = computed(() => list.value.reduce((max, t) => Math.max(max, t.id), 0) + 1);
  const shown = computed(() => list.value.filter((t) => t.title.includes(query.value)));
  const left = computed(() => list.value.filter((t) => !t.done).length);

  async function load(userId: string) {
    list.value = await invoke<Todo[]>("todos.load", { userId });
  }
  function add(title: string) {
    list.value.unshift({ id: nextId.value, title: title.trim(), done: false });
  }
  function remove(id: number) {
    list.value = list.value.filter((t) => t.id !== id);
  }
  return { list, query, shown, left, load, add, remove };
});
