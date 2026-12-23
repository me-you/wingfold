// Same data and the same page for every contender.
export interface Item {
  id: number;
  name: string;
  price: number;
}

export function pageData(id: string): { id: string; items: Item[] } {
  const items: Item[] = [];
  for (let i = 0; i < 20; i++) items.push({ id: i, name: `Item ${i} <&>`, price: i * 100 });
  return { id, items };
}
