// A page that keeps one text in localStorage, with no code from Blok.
const text = document.getElementById('text') as HTMLTextAreaElement

text.value = localStorage.getItem('notes') ?? ''
text.addEventListener('input', () => localStorage.setItem('notes', text.value))
document.getElementById('status')!.textContent = 'Ready'

export {}
