// Verifies that the native save dialog opens through the Tauri dialog plugin.
import { writeFileSync } from "node:fs";
import { join } from "node:path";

const defaultPath = `${process.cwd().replace(/\\/g, "/")}/out/dialog-test.epub`;

const CDP = "http://127.0.0.1:9222";
const targets = await (await fetch(`${CDP}/json/list`)).json();
const target = targets.find((entry) => entry.type === "page");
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
    const msgId = ++id;
    pending.set(msgId, resolve);
    ws.send(JSON.stringify({ id: msgId, method, params }));
  });

await send("Runtime.enable");
console.log("opening save dialog...");
const result = await send("Runtime.evaluate", {
  expression: `window.__TAURI__.dialog.save({ title: "Save test", defaultPath: ${JSON.stringify(defaultPath)}, filters: [{ name: "EPUB", extensions: ["epub"] }] })`,
  awaitPromise: true,
  returnByValue: true,
});
writeFileSync(
  join(process.cwd(), "screenshots", "dialog_result.json"),
  JSON.stringify(result, null, 2)
);
console.log("dialog result:", JSON.stringify(result));
ws.close();
