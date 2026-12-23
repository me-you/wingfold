<script>
  import "#lib/style.css";
  let { children } = $props();
</script>

<header>
  <a href="/">HN</a>
  <a href="/about">about</a>
</header>
<main>{@render children()}</main>
