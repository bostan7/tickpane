// The page of the quick-add popup, the small window the global hotkey opens.
import { mount } from "svelte";
import "./app.css";
import QuickAdd from "./quickadd/QuickAdd.svelte";
import { startSkin } from "./lib/skin";

const target = document.getElementById("app");
if (!target) throw new Error("#app root element is missing from quick-add.html");

// The skin is on the page before anything is drawn; a failure leaves the Default look.
await startSkin();

export default mount(QuickAdd, { target });
