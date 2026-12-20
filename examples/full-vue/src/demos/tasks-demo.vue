<script setup lang="ts">
import { ref, watch } from 'vue'
import { newId, type Task } from '../../../full-shared'
import { useTasks } from '../tasks'

const tasks = useTasks()
const title = ref('')
const priority = ref<Task['priority']>('normal')

const note = ref(localStorage.getItem('note') ?? '')
watch(note, text => localStorage.setItem('note', text))

function add() {
  const text = title.value.trim()
  if (!text) return
  tasks.items.push({ id: newId(), title: text, priority: priority.value, done: false })
  title.value = ''
}

function remove(id: string) {
  tasks.items = tasks.items.filter(t => t.id !== id)
}
</script>

<template>
  <div class="demo">
    <form @submit.prevent="add">
      <input v-model="title" type="text" maxlength="500" placeholder="New task" aria-label="New task" />
      <select v-model="priority" aria-label="Priority">
        <option value="low">low</option>
        <option value="normal">normal</option>
        <option value="high">high</option>
      </select>
      <button type="submit">Add</button>
    </form>
    <ul class="tasks">
      <li v-for="task in tasks.items" :key="task.id" :class="{ done: task.done }">
        <label><input v-model="task.done" type="checkbox" />{{ task.title }}</label>
        <small :class="task.priority">{{ task.priority }}</small>
        <button type="button" aria-label="Delete" @click="remove(task.id)">×</button>
      </li>
    </ul>
    <textarea v-model="note" aria-label="Note"></textarea>
  </div>
</template>
