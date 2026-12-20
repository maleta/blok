import '../../todo.css'
import { createPinia } from 'pinia'
import persist from 'pinia-plugin-persistedstate'
import { createApp } from 'vue'
import App from './App.vue'

createApp(App).use(createPinia().use(persist)).mount('#app')
