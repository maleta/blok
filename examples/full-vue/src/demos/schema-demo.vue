<script setup lang="ts">
import { tryRefusedWrite } from '../../../full-shared'
</script>

<template>
  <div class="demo">
    <button type="button" @click="tryRefusedWrite">Write an item that the schema does not know</button>
  </div>
</template>
