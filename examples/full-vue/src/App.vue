<script setup lang="ts">
import type { Component } from 'vue'
import { topics } from '../../full-shared'
import CommandList from './demos/command-list.vue'
import FileDemo from './demos/file-demo.vue'
import NetworkDemo from './demos/network-demo.vue'
import SandboxDemo from './demos/sandbox-demo.vue'
import SchemaDemo from './demos/schema-demo.vue'
import TasksDemo from './demos/tasks-demo.vue'

const demos: Record<string, Component> = {
  save: TasksDemo,
  data: FileDemo,
  schema: SchemaDemo,
  network: NetworkDemo,
  sandbox: SandboxDemo,
  make: CommandList,
}
</script>

<template>
  <div class="tour">
    <nav aria-label="Topics">
      <a v-for="topic in topics" :key="topic.id" :href="`#${topic.id}`">{{ topic.title }}</a>
    </nav>
    <main>
      <header>
        <h1>Blok tour</h1>
        <p>Everything a .blok document can do, in one document. This one is built with Vue.</p>
      </header>
      <section v-for="topic in topics" :id="topic.id" :key="topic.id">
        <h2>{{ topic.title }}</h2>
        <p v-for="line in topic.text" :key="line">{{ line }}</p>
        <ol v-if="topic.steps">
          <li v-for="step in topic.steps" :key="step">{{ step }}</li>
        </ol>
        <pre v-if="topic.code">{{ topic.code }}</pre>
        <component :is="demos[topic.id]" v-if="demos[topic.id]" />
      </section>
    </main>
  </div>
</template>
