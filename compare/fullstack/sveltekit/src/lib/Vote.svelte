<script lang="ts">
  let { points }: { points: number } = $props();
  let n = $state(points);
</script>

<button class="vote" onclick={() => n++}>▲ {n} points</button>
