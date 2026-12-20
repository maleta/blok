import type * as Blok from '@maleta/blokjs'

// BlokJS from vendor/blokjs.min.js.
type Store = { $state: { items: Todo[] } }
declare const blok: Omit<typeof Blok, 'store'> & {
  store(name: string, def: Blok.StoreDef): Store
  watch<T>(getter: () => T, callback: (value: T) => void, options?: { deep?: boolean }): () => void
}

interface Todo {
  id: string
  title: string
  done: boolean
}

const newId = (): string => crypto.randomUUID?.() ?? `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`

const stored = localStorage.getItem('todos')

const todos = blok.store('todos', {
  state: { items: (stored ? JSON.parse(stored).items : []) as Todo[] },
  methods: {
    add(title: string) {
      this.items.push({ id: newId(), title, done: false })
    },
    toggle(id: string) {
      const todo = this.items.find((t: Todo) => t.id === id)
      if (todo) todo.done = !todo.done
    },
    remove(id: string) {
      this.items = this.items.filter((t: Todo) => t.id !== id)
    },
    clearDone() {
      this.items = this.items.filter((t: Todo) => !t.done)
    },
  },
})
blok.watch(() => todos.$state, state => localStorage.setItem('todos', JSON.stringify(state)), { deep: true })

blok.mount('#app', {
  state: { title: '' },
  computed: {
    hasItems() {
      return this.store.todos.items.length > 0
    },
    remaining() {
      return `${this.store.todos.items.filter((t: Todo) => !t.done).length} left`
    },
  },
  methods: {
    add() {
      const text = this.title.trim()
      if (!text) return
      this.store.todos.add(text)
      this.title = ''
    },
    toggle(id: string) {
      this.store.todos.toggle(id)
    },
    remove(id: string) {
      this.store.todos.remove(id)
    },
    clearDone() {
      this.store.todos.clearDone()
    },
  },
  view: $ => ({
    main: {
      class: 'todos',
      children: [
        { h1: 'Todos' },
        {
          form: {
            submit: 'add',
            children: [
              { input: { type: 'text', model: $.title, placeholder: 'What needs doing?', 'aria-label': 'New todo' } },
              { button: { type: 'submit', text: 'Add' } },
            ],
          },
        },
        {
          when: $.hasItems,
          children: [
            {
              ul: {
                children: [
                  {
                    each: $.store.todos.items,
                    as: 'todo',
                    key: 'id',
                    children: [
                      {
                        li: {
                          class: { done: $.todo.done },
                          children: [
                            {
                              label: {
                                children: [
                                  { input: { type: 'checkbox', props: { checked: $.todo.done }, change: 'toggle(todo.id)' } },
                                  { span: { text: $.todo.title } },
                                ],
                              },
                            },
                            { button: { class: 'remove', type: 'button', 'aria-label': 'Delete', click: 'remove(todo.id)', text: '×' } },
                          ],
                        },
                      },
                    ],
                  },
                ],
              },
            },
          ],
        },
        {
          footer: {
            children: [
              { span: { text: $.remaining } },
              { button: { type: 'button', click: 'clearDone', text: 'Clear done' } },
            ],
          },
        },
      ],
    },
  }),
})
