// The page of the settings window, which "Settings…" in the tray menu opens.
import { mount } from "svelte";
import "./app.css";
import Settings from "./settings/Settings.svelte";

const target = document.getElementById("app");
if (!target) throw new Error("#app root element is missing from settings.html");

export default mount(Settings, { target });
