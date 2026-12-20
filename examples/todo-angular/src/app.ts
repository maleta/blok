import { Component, computed, effect, signal } from '@angular/core'

interface Todo {
  id: string
  title: string
  done: boolean
}

interface TodoList {
  items: Todo[]
}

const newId = (): string => crypto.randomUUID?.() ?? `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`
const stored = localStorage.getItem('todos')

@Component({
  selector: 'app-root',
  template: `
    <main class="todos">
      <h1>Todos</h1>
      <form (submit)="add($event)">
        <input type="text" [value]="title()" (input)="title.set(input.value)" #input placeholder="What needs doing?" aria-label="New todo" />
        <button type="submit">Add</button>
      </form>
      @if (todos().items.length) {
        <ul>
          @for (todo of todos().items; track todo.id) {
            <li [class.done]="todo.done">
              <label><input type="checkbox" [checked]="todo.done" (change)="toggle(todo.id)" /><span>{{ todo.title }}</span></label>
              <button class="remove" type="button" aria-label="Delete" (click)="remove(todo.id)">×</button>
            </li>
          }
        </ul>
      }
      <footer>
        <span>{{ remaining() }} left</span>
        <button type="button" (click)="clearDone()">Clear done</button>
      </footer>
    </main>
  `,
})
export class TodoApp {
  readonly todos = signal<TodoList>(stored ? JSON.parse(stored) : { items: [] })
  readonly title = signal('')
  readonly remaining = computed(() => this.todos().items.filter(t => !t.done).length)

  constructor() {
    effect(() => localStorage.setItem('todos', JSON.stringify(this.todos())))
  }

  add(event: Event): void {
    event.preventDefault()
    const text = this.title().trim()
    if (!text) return
    this.todos.update(list => ({ items: [...list.items, { id: newId(), title: text, done: false }] }))
    this.title.set('')
  }

  toggle(id: string): void {
    this.todos.update(list => ({ items: list.items.map(t => (t.id === id ? { ...t, done: !t.done } : t)) }))
  }

  remove(id: string): void {
    this.todos.update(list => ({ items: list.items.filter(t => t.id !== id) }))
  }

  clearDone(): void {
    this.todos.update(list => ({ items: list.items.filter(t => !t.done) }))
  }
}
