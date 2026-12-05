// cycleA and cycleB import each other, but nothing reaches either: both dead.
import { b } from "./cycleB";
export const a = () => b();
