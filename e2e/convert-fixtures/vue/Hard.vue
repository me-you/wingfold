<script setup lang="ts">
import { ref, nextTick } from 'vue'
const html = ref('<b>x</b>')
defineExpose({ html })
</script>

<template>
  <div v-html="html" v-focus />
  <component :is="'p'" />
</template>
