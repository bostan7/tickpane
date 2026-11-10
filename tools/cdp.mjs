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
//   fill:<name>=<text>  click the field and replace what it holds
//   key:<Enter|Escape|Tab|Backspace>   press a key in whatever has focus
//   wait:<ms>           waitfor:<text> (until the page shows it, 10 s at most)
//   gone:<text>         (until the page no longer shows it, 10 s at most)
//   text                print what the page shows
//   eval:<js>           print the value of an expression
//   shot:<png path>     save a picture of the page
//   size:<w>x<h>        lay the page out at another size ("size:" alone undoes it)
// An element is looked up by aria-label, then by data-day (calendar days), then
// by exact text. The port can be changed with CDP_PORT.
// The steps go to the widget's page; CDP_PAGE=quick-add sends them to the page
// of the quick-add popup instead. CDP_FOCUS=off leaves out the pretence that
// the page has the keyboard, for checking whether it really does.
// Exits with 1 if a step fails or the page reported an error meanwhile.
import { writeFile } from "node:fs/promises";

const port = Number(process.env.CDP_PORT ?? 9222);
const steps = process.argv.slice(2);
if (steps.length === 0) {
  console.error("no steps given; see the top of this file");
  process.exit(1);
}

// The app has two pages. Steps go to the widget unless CDP_PAGE=quick-add asks for the popup.
const popupWanted = process.env.CDP_PAGE === "quick-add";
const targets = await fetch(`http://127.0.0.1:${port}/json/list`).then((answer) => answer.json());
const page = targets.find((target) => target.type === "page" && target.url.includes("quick-add") === popupWanted);
if (!page) {
  console.error(`the ${popupWanted ? "popup" : "widget"}'s page was not found on the debugging port`);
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
};

async function press(name) {
  const key = KEYS[name];
  if (!key) throw new Error(`unknown key "${name}"`);
  const { text, ...plain } = key;
  await send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", ...key });
  await send("Input.dispatchKeyEvent", { type: "keyUp", ...plain });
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
