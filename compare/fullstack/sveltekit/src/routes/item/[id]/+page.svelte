<script lang="ts">
  import Vote from "#lib/Vote.svelte";
  let { data } = $props();
</script>

<svelte:head><title>{data.story.title}</title></svelte:head>

<article>
  <h1><a href={data.story.url}>{data.story.title}</a></h1>
  <div class="meta"><Vote points={data.story.points} /> by {data.story.by} {data.story.ago}</div>
  <ul class="comments">
    {#each data.comments as c (c.id)}
      <li>
        <div class="meta">{c.by} {c.ago}</div>
        <p>{c.text}</p>
      </li>
    {/each}
  </ul>
</article>
