<!-- Svelte 5, written like js-framework-benchmark's keyed svelte entry: $state.raw rows, a $state label per row. -->
<script>
  import { buildData as raw } from "../../../shared/data.js";

  class Row {
    id;
    label = $state("");
    constructor(id, label) {
      this.id = id;
      this.label = label;
    }
  }
  const buildData = (n) => raw(n).map((r) => new Row(r.id, r.label));

  let data = $state.raw([]);
  let selected = $state(0);

  const run = () => { data = buildData(1000); selected = 0; };
  const runLots = () => { data = buildData(10000); selected = 0; };
  const add = () => { data = [...data, ...buildData(1000)]; };
  const update = () => { for (let i = 0; i < data.length; i += 10) data[i].label += " !!!"; };
  const clear = () => { data = []; selected = 0; };
  const swapRows = () => {
    if (data.length > 998) {
      const d = data.slice();
      const t = d[1];
      d[1] = d[998];
      d[998] = t;
      data = d;
    }
  };
  const remove = (row) => { const i = data.indexOf(row); data = [...data.slice(0, i), ...data.slice(i + 1)]; };
</script>

<div class="container">
  <div class="jumbotron">
    <div class="row">
      <div class="col-md-6"><h1>Svelte</h1></div>
      <div class="col-md-6">
        <div class="row">
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="run" onclick={run}>Create 1,000 rows</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="runlots" onclick={runLots}>Create 10,000 rows</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="add" onclick={add}>Append 1,000 rows</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="update" onclick={update}>Update every 10th row</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="clear" onclick={clear}>Clear</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="swaprows" onclick={swapRows}>Swap Rows</button></div>
        </div>
      </div>
    </div>
  </div>
  <table class="table table-hover table-striped test-data">
    <tbody>
      {#each data as row (row.id)}
        <tr class={selected === row.id ? "danger" : ""}>
          <td class="col-md-1">{row.id}</td>
          <td class="col-md-4"><a onclick={() => (selected = row.id)}>{row.label}</a></td>
          <td class="col-md-1"><a onclick={() => remove(row)}><span class="glyphicon glyphicon-remove" aria-hidden="true"></span></a></td>
          <td class="col-md-6"></td>
        </tr>
      {/each}
    </tbody>
  </table>
  <span class="preloadicon glyphicon glyphicon-remove" aria-hidden="true"></span>
</div>
