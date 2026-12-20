<script setup lang="ts">
import { ref } from 'vue'
import { runAttempts, type Attempt } from '../../../full-shared'

const attempts = ref<Attempt[]>([])

async function run() {
  attempts.value = await runAttempts()
}
</script>

<template>
  <div class="demo">
    <button type="button" @click="run">Try to leave the sandbox</button>
    <ul v-if="attempts.length" class="results">
      <li v-for="attempt in attempts" :key="attempt.name">
        <span>{{ attempt.name }}</span>
        <strong :class="attempt.result">{{ attempt.result }}</strong>
      </li>
    </ul>
  </div>
</template>
