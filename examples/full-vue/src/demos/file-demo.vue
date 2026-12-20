<script setup lang="ts">
import { ref } from 'vue'
import { fileItems } from '../../../full-shared'

const items = ref('')
</script>

<template>
  <div class="demo">
    <button type="button" @click="items = fileItems()">Show the data</button>
    <pre v-if="items">{{ items }}</pre>
  </div>
</template>
