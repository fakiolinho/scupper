export function format(n: number): string {
  return pad(String(n)) + SEPARATOR;
}

function pad(s: string): string {
  return s.padStart(2, "0");
}

// Exported, never imported: dead.
export function formatDate(d: Date): string {
  return d.toISOString();
}

// Exported but only used here: the `export` is dead.
export const SEPARATOR = "-";
export const joined = ["a", "b"].join(SEPARATOR);
