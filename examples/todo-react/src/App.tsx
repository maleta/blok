import { useState, type FormEvent } from 'react'
import { newId, useTodos, type Todo } from './todos'

export function App() {
  const items = useTodos(state => state.items)
  const setItems = (change: (items: Todo[]) => Todo[]) => useTodos.setState(state => ({ items: change(state.items) }))
  const [title, setTitle] = useState('')
  const remaining = items.filter(t => !t.done).length

  function add(event: FormEvent) {
    event.preventDefault()
    const text = title.trim()
    if (!text) return
    setItems(list => [...list, { id: newId(), title: text, done: false }])
    setTitle('')
  }

  const toggle = (id: string) => setItems(list => list.map(t => (t.id === id ? { ...t, done: !t.done } : t)))
  const remove = (id: string) => setItems(list => list.filter(t => t.id !== id))
  const clearDone = () => setItems(list => list.filter(t => !t.done))

  return (
    <main className="todos">
      <h1>Todos</h1>
      <form onSubmit={add}>
        <input value={title} onChange={e => setTitle(e.target.value)} type="text" placeholder="What needs doing?" aria-label="New todo" />
        <button type="submit">Add</button>
      </form>
      {items.length > 0 && (
        <ul>
          {items.map(todo => (
            <li key={todo.id} className={todo.done ? 'done' : undefined}>
              <label>
                <input type="checkbox" checked={todo.done} onChange={() => toggle(todo.id)} />
                <span>{todo.title}</span>
              </label>
              <button className="remove" type="button" aria-label="Delete" onClick={() => remove(todo.id)}>
                ×
              </button>
            </li>
          ))}
        </ul>
      )}
      <footer>
        <span>{remaining} left</span>
        <button type="button" onClick={clearDone}>
          Clear done
        </button>
      </footer>
    </main>
  )
}
