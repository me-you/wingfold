<script lang="ts">
  import Vote from "#lib/Vote.svelte";
  let { data } = $props();
</script>

<svelte:head><title>Top stories</title></svelte:head>

<ol class="stories">
  {#each data.stories as s (s.id)}
    <li>
      <a href={s.url}>{s.title}</a>
      <span class="host">({s.host})</span>
      <div class="meta">
        <Vote points={s.points} /> by {s.by} {s.ago} | <a href="/item/{s.id}">{s.comments} comments</a>
      </div>
    </li>
  {/each}
</ol>
