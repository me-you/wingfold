<script setup lang="ts">
const { data: stories } = await useFetch("/api/stories");
useHead({ title: "Top stories" });
</script>

<template>
  <ol class="stories">
    <li v-for="s in stories" :key="s.id">
      <a :href="s.url">{{ s.title }}</a>
      <span class="host">({{ s.host }})</span>
      <div class="meta">
        <Vote :points="s.points" /> by {{ s.by }} {{ s.ago }} | <NuxtLink :to="`/item/${s.id}`">{{ s.comments }} comments</NuxtLink>
      </div>
    </li>
  </ol>
</template>
