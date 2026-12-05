export function greet(name: string): string {
  return `hello ${name}`;
}

// Exported but never imported anywhere: dead.
export function farewell(name: string): string {
  return `bye ${name}`;
}

export type Unused = { id: number };
