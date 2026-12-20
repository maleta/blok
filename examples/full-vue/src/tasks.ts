import { defineStore } from 'pinia'
import type { Task } from '../../full-shared'

/** The task list, kept in localStorage by the Pinia persistence plugin. */
export const useTasks = defineStore('tasks', {
  state: () => ({ items: [] as Task[] }),
  persist: true,
})
