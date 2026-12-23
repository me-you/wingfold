export default defineNuxtConfig({
  css: ["~/assets/style.css"],
  devtools: { enabled: false },
  telemetry: false,
  app: { head: { htmlAttrs: { lang: "en" } } },
});
