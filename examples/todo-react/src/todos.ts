import { create } from 'zustand'
import { persist } from 'zustand/middleware'

export interface Todo {
  id: string
  title: string
  done: boolean
}

/** The todo list, kept in localStorage by the zustand persist middleware. */
export const useTodos = create<{ items: Todo[] }>()(persist(() => ({ items: [] as Todo[] }), { name: 'todos' }))

export const newId = (): string => crypto.randomUUID?.() ?? `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`
