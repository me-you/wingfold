<script setup lang="ts">
const props = defineProps<{ points: number }>();
const n = ref(props.points);
</script>

<template>
  <button class="vote" @click="n++">▲ {{ n }} points</button>
</template>
