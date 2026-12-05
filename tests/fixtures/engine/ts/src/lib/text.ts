export function shout(s: string): string {
  return s.toUpperCase();
}

export class Greeter {
  greet(): string {
    return "hi";
  }
  unusedMethod(): string {
    return "never called";
  }
}
