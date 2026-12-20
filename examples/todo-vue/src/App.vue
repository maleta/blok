<script setup lang="ts">
import { computed, ref } from 'vue'
import { newId, useTodos } from './todos'

const todos = useTodos()
const title = ref('')

const remaining = computed(() => todos.items.filter(t => !t.done).length)

function add() {
  const text = title.value.trim()
  if (!text) return
  todos.items.push({ id: newId(), title: text, done: false })
  title.value = ''
}

function remove(id: string) {
  todos.items = todos.items.filter(t => t.id !== id)
}

function clearDone() {
  todos.items = todos.items.filter(t => !t.done)
}
</script>

<template>
  <main class="todos">
    <h1>Todos</h1>
    <form @submit.prevent="add">
      <input v-model="title" type="text" placeholder="What needs doing?" aria-label="New todo" />
      <button type="submit">Add</button>
    </form>
    <ul v-if="todos.items.length">
      <li v-for="todo in todos.items" :key="todo.id" :class="{ done: todo.done }">
        <label><input v-model="todo.done" type="checkbox" /><span>{{ todo.title }}</span></label>
        <button class="remove" type="button" aria-label="Delete" @click="remove(todo.id)">×</button>
      </li>
    </ul>
    <footer>
      <span>{{ remaining }} left</span>
      <button type="button" @click="clearDone">Clear done</button>
    </footer>
  </main>
</template>
