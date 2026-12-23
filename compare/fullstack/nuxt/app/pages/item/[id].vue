<script setup lang="ts">
const route = useRoute();
const { data } = await useFetch(`/api/item/${route.params.id}`);
if (!data.value) throw createError({ statusCode: 404, statusMessage: "Not found", fatal: true });
useHead({ title: data.value.story.title });
</script>

<template>
  <article v-if="data">
    <h1><a :href="data.story.url">{{ data.story.title }}</a></h1>
    <div class="meta"><Vote :points="data.story.points" /> by {{ data.story.by }} {{ data.story.ago }}</div>
    <ul class="comments">
      <li v-for="c in data.comments" :key="c.id">
        <div class="meta">{{ c.by }} {{ c.ago }}</div>
        <p>{{ c.text }}</p>
      </li>
    </ul>
  </article>
</template>
