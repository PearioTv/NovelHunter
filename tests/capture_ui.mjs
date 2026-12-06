// Capture the modern UI for the README.
import { writeFileSync } from "node:fs";
import { join } from "node:path";

const CDP = "http://127.0.0.1:9333";
const targets = await (await fetch(`${CDP}/json/list`)).json();
const target = targets.find((entry) => entry.type === "page" && entry.url.includes("ui_harness"));
if (!target) throw new Error("harness page not found");
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  ws.addEventListener("open", resolve, { once: true });
  ws.addEventListener("error", reject, { once: true });
});
let id = 0;
const pending = new Map();
ws.addEventListener("message", (event) => {
  const message = JSON.parse(event.data);
  if (message.id !== undefined) {
    const waiter = pending.get(message.id);
    if (waiter) {
      pending.delete(message.id);
      waiter(message);
    }
  }
});
const send = (method, params = {}) =>
  new Promise((resolve) => {
    const messageId = ++id;
    pending.set(messageId, resolve);
    ws.send(JSON.stringify({ id: messageId, method, params }));
  });
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function evaluate(expression) {
  const result = await send("Runtime.evaluate", {
    expression,
    awaitPromise: true,
    returnByValue: true,
    userGesture: true,
  });
  return result.result?.result?.value;
}

await send("Runtime.enable");
await send("Page.enable");
await send("Emulation.setDeviceMetricsOverride", {
  width: 1200,
  height: 840,
  deviceScaleFactor: 1,
  mobile: false,
});
await send("Page.reload", { ignoreCache: true });
await sleep(1800);
await evaluate(`(() => {
  const url = document.querySelector('#url');
  url.value = 'https://example.com/novel/the-test-book';
  url.dispatchEvent(new Event('input', { bubbles: true }));
  document.querySelector('#loadBtn').click();
})()`);
await sleep(900);
await evaluate(`(() => {
  document.querySelector('#rangeFrom').value = '77';
  document.querySelector('#rangeTo').value = '100';
  document.querySelector('#selectRange').click();
})()`);
await sleep(500);
const shot = await send("Page.captureScreenshot", { format: "png" });
writeFileSync(
  join(process.cwd(), "screenshots", "gui-loaded.png"),
  Buffer.from(shot.result.data, "base64")
);
console.log("screenshot saved");
ws.close();
