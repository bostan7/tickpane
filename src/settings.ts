// The page of the settings window, which "Settings…" in the tray menu opens.
import { mount } from "svelte";
import "./app.css";
import Settings from "./settings/Settings.svelte";
import { startSkin } from "./lib/skin";

const target = document.getElementById("app");
if (!target) throw new Error("#app root element is missing from settings.html");

// The skin is on the page before anything is drawn; a failure leaves the Default look.
await startSkin();

export default mount(Settings, { target });
