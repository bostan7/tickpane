import { mount } from "svelte";
import "./app.css";
import Widget from "./widget/Widget.svelte";
import { startSkin } from "./lib/skin";

const target = document.getElementById("app");
if (!target) throw new Error("#app root element is missing from index.html");

// The skin is on the page before anything is drawn; a failure leaves the Default look.
await startSkin();

export default mount(Widget, { target });
