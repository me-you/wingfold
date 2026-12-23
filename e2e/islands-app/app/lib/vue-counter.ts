// A built Vue component (as a library ships it): an island in VueBox.wf.
import { defineComponent, h, ref } from "vue";

export default defineComponent({
  props: { label: String, start: Number },
  emits: ["change"],
  setup(props, { emit }) {
    const n = ref(props.start ?? 0);
    return () =>
      h("button", { class: "vue-btn", onClick: () => { n.value++; emit("change", n.value); } }, `${props.label}: ${n.value}`);
  },
});
