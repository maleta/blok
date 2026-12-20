import { provideZonelessChangeDetection } from '@angular/core'
import { bootstrapApplication } from '@angular/platform-browser'
import { TodoApp } from './app'

bootstrapApplication(TodoApp, { providers: [provideZonelessChangeDetection()] }).catch(err => console.error(err))
