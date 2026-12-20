import { defineStore } from 'pinia'

export interface Todo {
  id: string
  title: string
  done: boolean
}

/** The todo list, kept in localStorage by the Pinia persistence plugin. */
export const useTodos = defineStore('todos', {
  state: () => ({ items: [] as Todo[] }),
  persist: true,
})

export const newId = (): string => crypto.randomUUID?.() ?? `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`
