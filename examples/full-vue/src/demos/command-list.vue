<script setup lang="ts">
import { commands } from '../../../full-shared'
</script>

<template>
  <dl class="demo commands">
    <template v-for="command in commands" :key="command.name">
      <dt>{{ command.name }}</dt>
      <dd>{{ command.text }}</dd>
    </template>
  </dl>
</template>
