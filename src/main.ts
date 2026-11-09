import { mount } from "svelte";
import "./app.css";
import Widget from "./widget/Widget.svelte";

const target = document.getElementById("app");
if (!target) throw new Error("#app root element is missing from index.html");

export default mount(Widget, { target });
