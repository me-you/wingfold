// Plain DOM, no framework: the floor the others are measured against.
// Rows are cloned from a template; every operation touches only what changes.
import { buildData } from "../../../shared/data.js";

const html = (s) => { const t = document.createElement("template"); t.innerHTML = s.trim(); return t.content.firstChild; };
const main = document.getElementById("main");
main.append(html(`<div class="container"><div class="jumbotron"><div class="row"><div class="col-md-6"><h1>Vanilla</h1></div><div class="col-md-6"><div class="row">
${[["run", "Create 1,000 rows"], ["runlots", "Create 10,000 rows"], ["add", "Append 1,000 rows"], ["update", "Update every 10th row"], ["clear", "Clear"], ["swaprows", "Swap Rows"]]
  .map(([id, t]) => `<div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="${id}">${t}</button></div>`).join("")}
</div></div></div></div><table class="table table-hover table-striped test-data"><tbody></tbody></table><span class="preloadicon glyphicon glyphicon-remove" aria-hidden="true"></span></div>`));
const tbody = main.querySelector("tbody");
const rowT = html(`<tr><td class="col-md-1"> </td><td class="col-md-4"><a> </a></td><td class="col-md-1"><a><span class="glyphicon glyphicon-remove" aria-hidden="true"></span></a></td><td class="col-md-6"></td></tr>`);

let data = [];
let rows = [];
let selectedTr = null;

function make(d) {
  const tr = rowT.cloneNode(true);
  const id = tr.firstChild;
  const a = id.nextSibling.firstChild;
  id.firstChild.nodeValue = d.id;
  a.firstChild.nodeValue = d.label;
  tr.__d = d;
  tr.__a = a;
  return tr;
}
function append(ds) {
  const f = document.createDocumentFragment();
  for (const d of ds) {
    const tr = make(d);
    rows.push(tr);
    f.append(tr);
  }
  tbody.append(f);
  data = data.concat(ds);
}
function clear() {
  tbody.textContent = "";
  data = [];
  rows = [];
  selectedTr = null;
}
const on = (id, fn) => document.getElementById(id).addEventListener("click", fn);
on("run", () => { clear(); append(buildData(1000)); });
on("runlots", () => { clear(); append(buildData(10000)); });
on("add", () => append(buildData(1000)));
on("clear", clear);
on("update", () => {
  for (let i = 0; i < data.length; i += 10) {
    data[i].label += " !!!";
    rows[i].__a.firstChild.nodeValue = data[i].label;
  }
});
on("swaprows", () => {
  if (rows.length <= 998) return;
  const a = rows[1], b = rows[998];
  const after = b.nextSibling;
  tbody.insertBefore(b, a);
  tbody.insertBefore(a, after);
  rows[1] = b; rows[998] = a;
  [data[1], data[998]] = [data[998], data[1]];
});
tbody.addEventListener("click", (e) => {
  const a = e.target.closest("a");
  if (!a) return;
  const tr = a.closest("tr");
  if (a.firstChild?.nodeType === 1) {
    const i = rows.indexOf(tr);
    tr.remove();
    rows.splice(i, 1);
    data.splice(i, 1);
    if (selectedTr === tr) selectedTr = null;
  } else {
    if (selectedTr) selectedTr.className = "";
    tr.className = "danger";
    selectedTr = tr;
  }
});
