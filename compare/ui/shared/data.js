// js-framework-benchmark's data: "adjective colour noun", with ids counting up.
// A seeded generator so every framework renders the same labels.
const A = ["pretty", "large", "big", "small", "tall", "short", "long", "handsome", "plain", "quaint", "clean", "elegant", "easy", "angry", "crazy", "helpful", "mushy", "odd", "unsightly", "adorable", "important", "inexpensive", "cheap", "expensive", "fancy"];
const C = ["red", "yellow", "blue", "green", "pink", "brown", "purple", "brown", "white", "black", "orange"];
const N = ["table", "chair", "house", "bbq", "desk", "car", "pony", "cookie", "sandwich", "burger", "pizza", "mouse", "keyboard"];
let seed = 1;
const rnd = (max) => (seed = (seed * 16807) % 2147483647) % max;
let nextId = 1;
export function buildData(count) {
  const data = new Array(count);
  for (let i = 0; i < count; i++) data[i] = { id: nextId++, label: `${A[rnd(A.length)]} ${C[rnd(C.length)]} ${N[rnd(N.length)]}` };
  return data;
}
