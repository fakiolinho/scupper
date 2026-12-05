import { createApp } from "vue";
import App from "./App.vue";
import { format } from "@/lib";
import type { Options } from "./lib/types";

const messages = import.meta.glob("./locales/*.ts");
const opts: Options = { lang: "en" };
createApp(App).mount("#app");
console.log(format(1), messages, opts);
