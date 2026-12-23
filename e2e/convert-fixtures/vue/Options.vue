<script>
export default {
  props: { step: { type: Number, default: 1 } },
  emits: ['reached'],
  data() {
    return { total: 0, history: [] }
  },
  computed: {
    label() {
      return `Total ${this.total}`
    },
  },
  methods: {
    add() {
      this.total += this.step
      this.history = [...this.history, this.total]
      if (this.total >= 3) this.$emit('reached', this.total)
    },
  },
}
</script>

<template>
  <section>
    <button @click="add">{{ label }}</button>
    <ol><li v-for="h in history" :key="h">{{ h }}</li></ol>
  </section>
</template>
