import { App } from "@/app/App";
import { render } from "@solidjs/web";

const root = document.getElementById("root");
if (root) render(() => <App />, root);
