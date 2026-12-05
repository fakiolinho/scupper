// cycleA and cycleB import each other, but nothing reaches either: both dead.
import dayjs from "dayjs";
import { b } from "./cycleB";
export const a = () => b() + dayjs().year();
