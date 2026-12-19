// The speed graphs' cells: shares (0 to 1, oldest first) averaged into columns, each column
// the number of lit cells out of `rows`. Anything moving lights at least one.
export function cellColumns(shares: number[], cols: number, rows: number): number[] {
  if (!shares.length) return Array(cols).fill(0);
  const out: number[] = [];
  for (let i = 0; i < cols; i++) {
    const a = Math.floor((i * shares.length) / cols);
    const b = Math.min(shares.length, Math.max(a + 1, Math.floor(((i + 1) * shares.length) / cols)));
    let s = 0;
    for (let j = a; j < b; j++) s += shares[j];
    const v = s / (b - a);
    out.push(v > 0 ? Math.max(1, Math.round(v * rows)) : 0);
  }
  return out;
}
