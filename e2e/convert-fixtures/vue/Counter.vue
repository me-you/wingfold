<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import Badge from './Badge.vue'

const props = withDefaults(defineProps<{ label?: string; start?: number }>(), {
  label: 'Count',
  start: 0,
})
const emit = defineEmits<{ (e: 'change', value: number): void }>()

const count = ref(props.start)
const name = ref('')
const items = ref<string[]>(['a', 'b'])
const double = computed(() => count.value * 2)
const big = computed(() => count.value >= 3)
const changes = ref(0)

function inc() {
  count.value++
  emit('change', count.value)
}

watch(count, () => {
  changes.value++
})
</script>

<template>
  <div class="counter" :class="{ big: big }">
    <button class="inc" @click="inc">{{ label }}: {{ count }}</button>
    <button class="add" @click.prevent="items.push(name || 'x')">Add</button>
    <p class="double">Doubled {{ double }}</p>
    <p v-if="big" class="msg">lots</p>
    <p v-else-if="count > 0" class="msg">a few</p>
    <p v-else class="msg">not yet</p>
    <input v-model="name" />
    <p class="hello" :style="{ fontWeight: 'bold' }">Hello {{ name }}</p>
    <ul>
      <li v-for="(it, i) in items" :key="i">{{ i }}:{{ it }}</li>
    </ul>
    <Badge :n="changes" />
    <slot name="footer" :count="count">
      <small class="fallback">footer</small>
    </slot>
  </div>
</template>

<style scoped>
.counter { padding: 4px; }
</style>
