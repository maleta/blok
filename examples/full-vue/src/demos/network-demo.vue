<script setup lang="ts">
import { ref } from 'vue'
import { temperature } from '../../../full-shared'

const answer = ref('')
const loading = ref(false)

async function ask() {
  loading.value = true
  answer.value = await temperature()
  loading.value = false
}
</script>

<template>
  <div class="demo">
    <button type="button" :disabled="loading" @click="ask">Get the temperature in Belgrade</button>
    <p v-if="answer" role="status">{{ answer }}</p>
  </div>
</template>
