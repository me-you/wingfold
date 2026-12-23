export function primesUpTo(n: number): string {
  let found = 0;
  for (let i = 2; i <= n; i++) {
    let prime = true;
    for (let k = 2; k * k <= i; k++) if (i % k === 0) prime = false;
    if (prime) found++;
  }
  return `${found} (${typeof document === "undefined" ? "worker" : "page"})`;
}
