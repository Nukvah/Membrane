// The app's own words for sizes, speeds and times (format.rs).
export function size(b: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let u = 0;
  while (b >= 1000 && u < units.length - 1) {
    b /= 1000;
    u++;
  }
  return `${u === 0 || b >= 100 ? Math.floor(b) : b.toFixed(1)} ${units[u]}`;
}
export const speed = (b: number) => `${size(Math.max(0, b))}/s`;
export const num = (n: number) => Math.round(n).toLocaleString("en-US");
export const plural = (n: number, one: string, many = one + "s") => `${num(n)} ${n === 1 ? one : many}`;
export const percent = (x: number) => `${Math.floor(x * 100 + 1e-9)}%`;
export function eta(s: number): string {
  if (s < 60) return `${Math.floor(s)} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`;
  return `${Math.floor(s / 86400)} d`;
}
const pad = (n: number) => String(n).padStart(2, "0");
export const clock = (t: number) => `${pad(new Date(t).getHours())}:${pad(new Date(t).getMinutes())}`;
export const date = (t: number, o: Intl.DateTimeFormatOptions) => new Date(t).toLocaleDateString("en-US", o);
/** Whole days between a time and now: 0 today, 1 yesterday. */
export function daysAgo(t: number): number {
  const day = (x: number) => new Date(x).setHours(0, 0, 0, 0);
  return Math.round((day(Date.now()) - day(t)) / 86_400_000);
}
export function stamp(t: number | null): string {
  if (t === null) return "–";
  const d = daysAgo(t);
  return d <= 0 ? `today ${clock(t)}` : d === 1 ? `yesterday ${clock(t)}` : `${date(t, { month: "short", day: "numeric" })}, ${clock(t)}`;
}
