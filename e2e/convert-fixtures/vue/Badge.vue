<script setup lang="ts">
defineProps<{ n: number }>()
</script>

<template>
  <span class="badge">Changes {{ n }}</span>
</template>
