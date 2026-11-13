// Drives the widget's page through the DevTools protocol, for what UI Automation
// (widget-tests.ps1) cannot do: hovering, real key presses, reading the page's
// own text and errors, and pictures of the page as it is drawn. Nothing here
// moves the real mouse or needs the widget in front.
//
// Start a debug build with the port open (PowerShell):
//   $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9222"
//   src-tauri\target\debug\tickpane.exe
// then give the steps as arguments:
//   node tools/cdp.mjs "click:Complete Call dentist" "wait:300" text
//
// Steps
//   click:<name>        click the element with that accessible name or exact text
//   dblclick:<name>     double-click it
//   hover:<name>        move the pointer over it
//   unhover             move the pointer to the page's top left corner, over
//                       nothing, so that no hover style shows
//   fill:<name>=<text>  click the field and replace what it holds
//   key:<Enter|Escape|Tab|Backspace>   press a key in whatever has focus
//   press:<Ctrl+Alt+Y>  press a key together with modifier keys, in whatever has focus
//   slide:<label>=<v1>,<v2>,…  move the slider with that label through the
//                       values, as a drag does, and let go at the last one
//   wait:<ms>           waitfor:<text> (until the page shows it, 10 s at most)
//   gone:<text>         (until the page no longer shows it, 10 s at most)
//   text                print what the page shows
//   eval:<js>           print the value of an expression
//   shot:<png path>     save a picture of the page
//   size:<w>x<h>        lay the page out at another size ("size:" alone undoes it)
// An element is looked up by aria-label, then by data-day (calendar days), then
// by exact text. The port is CDP_PORT if set, else the DevTools port in
// .tickpane-test/rig.json (written by tools/rig.ps1 start) if that file exists,
// else 9222.
// The steps go to the widget's page; CDP_PAGE=quick-add sends them to the page
// of the quick-add popup instead, and CDP_PAGE=settings to the settings
// window's, which has to be open. CDP_FOCUS=off leaves out the pretence that
// the page has the keyboard, for checking whether it really does.
// Exits with 1 if a step fails or the page reported an error meanwhile.
import { writeFile } from "node:fs/promises";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// The port: CDP_PORT, else the DevTools port that tools/rig.ps1 saved for this
// checkout in .tickpane-test/rig.json, else 9222.
function devtoolsPort() {
  if (process.env.CDP_PORT) return Number(process.env.CDP_PORT);
  try {
    const file = fileURLToPath(new URL("../.tickpane-test/rig.json", import.meta.url));
    const saved = Number(JSON.parse(readFileSync(file, "utf8").replace(/^\uFEFF/, "")).ports?.devtools);
    if (saved > 0) return saved;
  } catch {}
  return 9222;
}
const port = devtoolsPort();
const steps = process.argv.slice(2);
if (steps.length === 0) {
  console.error("no steps given; see the top of this file");
  process.exit(1);
}

// The app has three pages. Steps go to the widget unless CDP_PAGE asks for another.
const pages = {
  widget: (url) => !/quick-add|settings/.test(url),
  "quick-add": (url) => url.includes("quick-add"),
  settings: (url) => url.includes("settings"),
};
const wanted = process.env.CDP_PAGE ?? "widget";
if (!pages[wanted]) {
  console.error(`CDP_PAGE must be one of ${Object.keys(pages).join(", ")}`);
  process.exit(1);
}
const targets = await fetch(`http://127.0.0.1:${port}/json/list`).then((answer) => answer.json());
const page = targets.find((target) => target.type === "page" && pages[wanted](target.url));
if (!page) {
  console.error(`the ${wanted} page was not found on the debugging port`);
  process.exit(1);
}

const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  socket.onopen = resolve;
  socket.onerror = () => reject(new Error("could not connect to the page"));
});

let nextId = 1;
const waiting = new Map();
const problems = [];
socket.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.id) {
    const call = waiting.get(message.id);
    waiting.delete(message.id);
    if (message.error) call?.reject(new Error(message.error.message));
    else call?.resolve(message.result);
  } else if (message.method === "Runtime.exceptionThrown") {
    const details = message.params.exceptionDetails;
    problems.push(`uncaught: ${details.exception?.description ?? details.text}`);
  } else if (message.method === "Runtime.consoleAPICalled" && message.params.type === "error") {
    problems.push(`console.error: ${message.params.args.map((arg) => arg.value ?? arg.description ?? "").join(" ")}`);
  }
};

function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    const id = nextId++;
    const timer = setTimeout(() => {
      waiting.delete(id);
      reject(new Error(`${method} got no answer`));
    }, 15_000);
    waiting.set(id, {
      resolve: (value) => (clearTimeout(timer), resolve(value)),
      reject: (error) => (clearTimeout(timer), reject(error)),
    });
    socket.send(JSON.stringify({ id, method, params }));
  });
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function evaluate(expression) {
  const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
  return result.value;
}

// Runs in the page: the middle of the element called `name`, scrolled into view.
const LOCATE = `(name) => {
  const shown = (el) => { const box = el.getBoundingClientRect(); return box.width > 0 && box.height > 0; };
  const all = [...document.querySelectorAll("body *")].filter(shown);
  const pressable = "button, input, [role=menuitemradio], [role=option], [role=radio]";
  const found = all.find((el) => el.getAttribute("aria-label") === name)
    ?? all.find((el) => el.dataset.day === name)
    ?? all.find((el) => el.matches(pressable) && el.textContent.trim() === name)
    ?? all.find((el) => el.children.length === 0 && el.textContent.trim() === name);
  if (!found) return null;
  found.scrollIntoView({ block: "nearest" });
  const box = found.getBoundingClientRect();
  return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
}`;

async function locate(name) {
  const point = await evaluate(`(${LOCATE})(${JSON.stringify(name)})`);
  if (!point) throw new Error(`nothing on the page is called "${name}"`);
  return point;
}

async function hover(name) {
  const point = await locate(name);
  await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: point.x, y: point.y });
  // Let hover styles apply; some buttons only take clicks while their row is hovered.
  await sleep(120);
  return point;
}

async function click(name, clickCount = 1) {
  const point = await hover(name);
  for (let count = 1; count <= clickCount; count++) {
    const press = { x: point.x, y: point.y, button: "left", clickCount: count };
    await send("Input.dispatchMouseEvent", { type: "mousePressed", ...press });
    await send("Input.dispatchMouseEvent", { type: "mouseReleased", ...press });
  }
}

const KEYS = {
  Enter: { key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r" },
  Escape: { key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 },
  Tab: { key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 },
  Backspace: { key: "Backspace", code: "Backspace", windowsVirtualKeyCode: 8 },
  Space: { key: " ", code: "Space", windowsVirtualKeyCode: 32, text: " " },
  ArrowUp: { key: "ArrowUp", code: "ArrowUp", windowsVirtualKeyCode: 38 },
  ArrowDown: { key: "ArrowDown", code: "ArrowDown", windowsVirtualKeyCode: 40 },
  ArrowLeft: { key: "ArrowLeft", code: "ArrowLeft", windowsVirtualKeyCode: 37 },
  ArrowRight: { key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 },
  Home: { key: "Home", code: "Home", windowsVirtualKeyCode: 36 },
  End: { key: "End", code: "End", windowsVirtualKeyCode: 35 },
};

async function press(name) {
  const key = KEYS[name];
  if (!key) throw new Error(`unknown key "${name}"`);
  const { text, ...plain } = key;
  await send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", ...key });
  await send("Input.dispatchKeyEvent", { type: "keyUp", ...plain });
}

// The bits the protocol uses for modifier keys, and the key codes Windows gives them.
const MODIFIERS = { alt: { bit: 1, code: 18, key: "Alt" }, ctrl: { bit: 2, code: 17, key: "Control" }, win: { bit: 4, code: 91, key: "Meta" }, shift: { bit: 8, code: 16, key: "Shift" } };
const NAMED = { space: 32, enter: 13, tab: 9, escape: 27, insert: 45, delete: 46, home: 36, end: 35, pageup: 33, pagedown: 34, up: 38, down: 40, left: 37, right: 39 };

/** Presses a key with modifier keys held, each going down and coming up as on a keyboard. */
async function pressCombination(text) {
  const parts = text.split("+").map((part) => part.trim().toLowerCase());
  const held = parts.filter((part) => MODIFIERS[part]).map((part) => MODIFIERS[part]);
  const name = parts.find((part) => !MODIFIERS[part]);
  const functionKey = /^f(\d{1,2})$/.exec(name ?? "");
  const code = functionKey ? 111 + Number(functionKey[1]) : (NAMED[name] ?? (name?.length === 1 ? name.toUpperCase().charCodeAt(0) : undefined));
  if (code === undefined) throw new Error(`cannot read the key in "${text}"`);

  let modifiers = 0;
  for (const each of held) {
    modifiers |= each.bit;
    await send("Input.dispatchKeyEvent", { type: "rawKeyDown", modifiers, windowsVirtualKeyCode: each.code, key: each.key });
  }
  const key = name.length === 1 ? name : name[0].toUpperCase() + name.slice(1);
  await send("Input.dispatchKeyEvent", { type: "rawKeyDown", modifiers, windowsVirtualKeyCode: code, key });
  await send("Input.dispatchKeyEvent", { type: "keyUp", modifiers, windowsVirtualKeyCode: code, key });
  for (const each of held.reverse()) {
    modifiers &= ~each.bit;
    await send("Input.dispatchKeyEvent", { type: "keyUp", modifiers, windowsVirtualKeyCode: each.code, key: each.key });
  }
}

/** Moves a slider through the values the way a drag does: "input" at each, "change" when let go. */
async function slide(label, values) {
  const found = await evaluate(`(() => {
    const label = [...document.querySelectorAll("label")].find((each) => each.textContent.trim() === ${JSON.stringify(label)});
    const slider = label ? document.getElementById(label.htmlFor) : document.querySelector('input[type=range][aria-label=${JSON.stringify(label)}]');
    if (!slider) return false;
    window.__slider = slider;
    return true;
  })()`);
  if (!found) throw new Error(`no slider is labelled "${label}"`);
  for (const value of values) {
    // Through the element's own setter, which is what tells the page's framework that the value changed.
    await evaluate(`(() => {
      const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
      setValue.call(window.__slider, ${JSON.stringify(String(value))});
      window.__slider.dispatchEvent(new Event("input", { bubbles: true }));
    })()`);
    await sleep(60);
  }
  await evaluate(`window.__slider.dispatchEvent(new Event("change", { bubbles: true }))`);
}

async function until(what, check) {
  for (let tries = 0; tries < 100; tries++) {
    if (await check()) return;
    await sleep(100);
  }
  throw new Error(`gave up waiting: ${what}`);
}

const pageText = () => evaluate("document.body.innerText");

async function run(step) {
  const colon = step.indexOf(":");
  const verb = colon === -1 ? step : step.slice(0, colon);
  const rest = colon === -1 ? "" : step.slice(colon + 1);
  switch (verb) {
    case "click":
      return click(rest);
    case "dblclick":
      return click(rest, 2);
    case "hover":
      return hover(rest);
    case "unhover":
      await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 0, y: 0 });
      return sleep(120);
    case "fill": {
      const equals = rest.indexOf("=");
      const [name, text] = [rest.slice(0, equals), rest.slice(equals + 1)];
      await click(name);
      await evaluate("document.activeElement.select?.()");
      if (text === "") await press("Backspace");
      else await send("Input.insertText", { text });
      return;
    }
    case "key":
      return press(rest);
    case "press":
      return pressCombination(rest);
    case "slide": {
      const equals = rest.indexOf("=");
      return slide(rest.slice(0, equals), rest.slice(equals + 1).split(",").map(Number));
    }
    case "wait":
      return sleep(Number(rest));
    case "waitfor":
      return until(`"${rest}" to show`, async () => (await pageText()).includes(rest));
    case "gone":
      return until(`"${rest}" to go`, async () => !(await pageText()).includes(rest));
    case "text":
      return console.log(await pageText());
    case "eval":
      return console.log(JSON.stringify(await evaluate(rest), null, 2));
    case "size": {
      // Lays the page out as if the widget had this size, without touching the window. "size:" undoes it.
      if (rest === "") return send("Emulation.clearDeviceMetricsOverride");
      const [width, height] = rest.split("x").map(Number);
      const deviceScaleFactor = await evaluate("devicePixelRatio");
      return send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor, mobile: false });
    }
    case "shot": {
      // The window is see-through; give the picture a dark backing in place of the blur behind it.
      await evaluate("document.documentElement.style.background = '#1e1e22'");
      await sleep(80);
      const { data } = await send("Page.captureScreenshot", { format: "png" });
      await evaluate("document.documentElement.style.background = ''");
      await writeFile(rest, Buffer.from(data, "base64"));
      return console.log(`picture saved: ${rest}`);
    }
    default:
      throw new Error(`unknown step "${step}"`);
  }
}

await send("Runtime.enable");
await send("Page.enable");
// Lets fields take focus and typing even though the widget is not the active window.
// CDP_FOCUS=off leaves the page as it is, for checking who really has the keyboard.
if (process.env.CDP_FOCUS !== "off") await send("Emulation.setFocusEmulationEnabled", { enabled: true });

let failed = false;
for (const step of steps) {
  try {
    await run(step);
    if (!/^(text|eval|shot|wait)(:|$)/.test(step)) console.log(`ok   ${step}`);
  } catch (error) {
    console.log(`FAIL ${step}: ${error.message}`);
    failed = true;
    break;
  }
}
await sleep(150);
for (const problem of problems) console.log(`PAGE ERROR ${problem}`);
socket.close();
process.exit(failed || problems.length > 0 ? 1 : 0);
