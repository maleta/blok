import type * as Blok from '@maleta/blokjs'
import { commands, fileItems, newId, runAttempts, temperature, topics, tryRefusedWrite, type Attempt, type Task } from '../../full-shared'

// BlokJS from vendor/blokjs.min.js.
type Store = { $state: { items: Task[] } }
declare const blok: Omit<typeof Blok, 'store'> & {
  store(name: string, def: Blok.StoreDef): Store
  watch<T>(getter: () => T, callback: (value: T) => void, options?: { deep?: boolean }): () => void
}

const stored = localStorage.getItem('tasks')

const tasks = blok.store('tasks', {
  state: { items: (stored ? JSON.parse(stored).items : []) as Task[] },
  methods: {
    add(title: string, priority: Task['priority']) {
      this.items.push({ id: newId(), title, priority, done: false })
    },
    toggle(id: string) {
      const task = this.items.find((t: Task) => t.id === id)
      if (task) task.done = !task.done
    },
    remove(id: string) {
      this.items = this.items.filter((t: Task) => t.id !== id)
    },
  },
})
blok.watch(() => tasks.$state, state => localStorage.setItem('tasks', JSON.stringify(state)), { deep: true })

blok.component('TasksDemo', {
  state: { title: '', priority: 'normal', note: localStorage.getItem('note') ?? '' },
  watch: {
    note(text: string) {
      localStorage.setItem('note', text)
    },
  },
  methods: {
    add() {
      const text = this.title.trim()
      if (!text) return
      this.store.tasks.add(text, this.priority)
      this.title = ''
    },
    toggle(id: string) {
      this.store.tasks.toggle(id)
    },
    remove(id: string) {
      this.store.tasks.remove(id)
    },
  },
  view: $ => ({
    div: {
      class: 'demo',
      children: [
        {
          form: {
            submit: 'add',
            children: [
              { input: { type: 'text', model: $.title, maxlength: 500, placeholder: 'New task', 'aria-label': 'New task' } },
              {
                select: {
                  model: $.priority,
                  'aria-label': 'Priority',
                  children: ['low', 'normal', 'high'].map(value => ({ option: { value, text: value } })),
                },
              },
              { button: { type: 'submit', text: 'Add' } },
            ],
          },
        },
        {
          ul: {
            class: 'tasks',
            children: [
              {
                each: $.store.tasks.items,
                as: 'task',
                key: 'id',
                children: [
                  {
                    li: {
                      class: { done: $.task.done },
                      children: [
                        {
                          label: {
                            children: [
                              { input: { type: 'checkbox', props: { checked: $.task.done }, change: 'toggle(task.id)' } },
                              { span: { text: $.task.title } },
                            ],
                          },
                        },
                        { small: { class: $.task.priority, text: $.task.priority } },
                        { button: { type: 'button', 'aria-label': 'Delete', click: 'remove(task.id)', text: '×' } },
                      ],
                    },
                  },
                ],
              },
            ],
          },
        },
        { textarea: { model: $.note, 'aria-label': 'Note' } },
      ],
    },
  }),
})

blok.component('FileDemo', {
  state: { items: '' },
  methods: {
    show() {
      this.items = fileItems()
    },
  },
  view: $ => ({
    div: {
      class: 'demo',
      children: [
        { button: { type: 'button', click: 'show', text: 'Show the data' } },
        { when: $.items, children: [{ pre: { text: $.items } }] },
      ],
    },
  }),
})

blok.component('SchemaDemo', {
  methods: { tryRefusedWrite },
  view: () => ({
    div: {
      class: 'demo',
      children: [{ button: { type: 'button', click: 'tryRefusedWrite', text: 'Write an item that the schema does not know' } }],
    },
  }),
})

blok.component('NetworkDemo', {
  state: { answer: '' },
  methods: {
    async ask() {
      this.answer = await temperature()
    },
  },
  view: $ => ({
    div: {
      class: 'demo',
      children: [
        { button: { type: 'button', props: { disabled: $.loading.ask }, click: 'ask', text: 'Get the temperature in Belgrade' } },
        { when: $.answer, children: [{ p: { role: 'status', text: $.answer } }] },
      ],
    },
  }),
})

blok.component('SandboxDemo', {
  state: { attempts: [] as Attempt[] },
  methods: {
    async run() {
      this.attempts = await runAttempts()
    },
  },
  view: $ => ({
    div: {
      class: 'demo',
      children: [
        { button: { type: 'button', click: 'run', text: 'Try to leave the sandbox' } },
        {
          when: ($: { attempts: Attempt[] }) => $.attempts.length > 0,
          children: [
            {
              ul: {
                class: 'results',
                children: [
                  {
                    each: $.attempts,
                    as: 'attempt',
                    key: 'name',
                    children: [{ li: { children: [{ span: { text: $.attempt.name } }, { strong: { class: $.attempt.result, text: $.attempt.result } }] } }],
                  },
                ],
              },
            },
          ],
        },
      ],
    },
  }),
})

blok.component('CommandList', {
  view: () => ({
    dl: { class: 'demo commands', children: commands.flatMap(command => [{ dt: command.name }, { dd: command.text }]) },
  }),
})

const demos = { save: 'TasksDemo', data: 'FileDemo', schema: 'SchemaDemo', network: 'NetworkDemo', sandbox: 'SandboxDemo', make: 'CommandList' }

blok.mount('#app', {
  state: { topics: topics.map(topic => ({ ...topic, href: `#${topic.id}` })) },
  view: $ => ({
    div: {
      class: 'tour',
      children: [
        {
          nav: {
            'aria-label': 'Topics',
            children: [{ each: $.topics, as: 'topic', key: 'id', children: [{ a: { bind: { href: $.topic.href }, text: $.topic.title } }] }],
          },
        },
        {
          main: {
            children: [
              {
                header: {
                  children: [
                    { h1: 'Blok tour' },
                    { p: 'Everything a .blok document can do, in one document. This one is built with BlokJS.' },
                  ],
                },
              },
              {
                each: $.topics,
                as: 'topic',
                key: 'id',
                children: [
                  {
                    section: {
                      bind: { id: $.topic.id },
                      children: [
                        { h2: { text: $.topic.title } },
                        { each: $.topic.text, as: 'line', children: [{ p: { text: $.line } }] },
                        {
                          when: $.topic.steps,
                          children: [{ ol: { children: [{ each: $.topic.steps, as: 'step', children: [{ li: { text: $.step } }] }] } }],
                        },
                        { when: $.topic.code, children: [{ pre: { text: $.topic.code } }] },
                        ...Object.entries(demos).map(([id, demo]) => ({ when: ($: { topic: { id: string } }) => $.topic.id === id, children: [{ [demo]: {} }] })),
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
  }),
})
