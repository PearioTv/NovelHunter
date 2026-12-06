// Headless UI test for range selection + TXT/EPUB export buttons.
const CDP = "http://127.0.0.1:9333";
const PAGE = "http://127.0.0.1:8768/tests/ui_harness/index.html";

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function findTarget() {
  for (let i = 0; i < 40; i += 1) {
    try {
      const targets = await (await fetch(`${CDP}/json/list`)).json();
      const target = targets.find((entry) => entry.type === "page" && entry.url.includes("ui_harness"));
      if (target) return target;
    } catch (_) {}
    await sleep(500);
  }
  throw new Error("headless page not found");
}

const target = await findTarget();
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  ws.addEventListener("open", resolve, { once: true });
  ws.addEventListener("error", reject, { once: true });
});
let nextId = 0;
const pending = new Map();
const consoleErrors = [];
ws.addEventListener("message", (event) => {
  const message = JSON.parse(event.data);
  if (message.id !== undefined) {
    const waiter = pending.get(message.id);
    if (waiter) {
      pending.delete(message.id);
      if (message.error) waiter.reject(new Error(JSON.stringify(message.error)));
      else waiter.resolve(message.result);
    }
    return;
  }
  if (message.method === "Runtime.exceptionThrown") {
    consoleErrors.push(message.params.exceptionDetails?.exception?.description || "exception");
  }
  if (message.method === "Runtime.consoleAPICalled" && message.params.type === "error") {
    consoleErrors.push(message.params.args.map((arg) => arg.value ?? arg.description ?? "").join(" "));
  }
});
const send = (method, params = {}, timeout = 30000) =>
  new Promise((resolve, reject) => {
    const id = ++nextId;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
    setTimeout(() => {
      if (pending.has(id)) {
        pending.delete(id);
        reject(new Error(`timeout ${method}`));
      }
    }, timeout);
  });
async function evaluate(expression, timeout = 30000) {
  const result = await send(
    "Runtime.evaluate",
    { expression, awaitPromise: true, returnByValue: true, userGesture: true },
    timeout
  );
  if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails));
  return result.result.value;
}

const pass = [];
const fail = [];
function check(name, ok, detail = "") {
  (ok ? pass : fail).push(name + (detail ? ` — ${detail}` : ""));
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail ? ` — ${detail}` : ""}`);
}

await send("Runtime.enable");
await sleep(1000);

const init = await evaluate(`({
  ready: document.readyState,
  dark: getComputedStyle(document.body).backgroundColor,
  range: !!document.querySelector('#rangeFrom') && !!document.querySelector('#rangeTo'),
  txt: !!document.querySelector('#saveTxtBtn'),
  adapters: document.querySelectorAll('#adapter option').length,
  mock: !!window.__TAURI__,
})`);
console.log("init:", JSON.stringify(init));
check("page ready", init.ready === "complete");
check("mock bridge", init.mock);
check("dark theme", /rgb\(6, 10, 17\)/.test(init.dark), init.dark);
check("range controls", init.range);
check("TXT button", init.txt);
check("adapters loaded", init.adapters >= 2, String(init.adapters));

await evaluate(`(() => {
  const url = document.querySelector('#url');
  url.value = 'http://mock.invalid/book';
  url.dispatchEvent(new Event('input', { bubbles: true }));
  document.querySelector('#loadBtn').click();
})()`);
await sleep(800);
const loaded = await evaluate(`({
  rows: document.querySelectorAll('.chapter-row').length,
  selected: document.querySelectorAll('.chapter-row input:checked').length,
  title: document.querySelector('#bookTitle').value,
  author: document.querySelector('#bookAuthor').value,
  buildLabel: document.querySelector('#buildBtn').textContent,
  txtLabel: document.querySelector('#saveTxtBtn').textContent,
})`);
console.log("loaded:", JSON.stringify(loaded));
check("120 mock chapters", loaded.rows === 120, String(loaded.rows));
check("all selected initially", loaded.selected === 120, String(loaded.selected));
check("metadata filled", loaded.title === "The Test Book" && loaded.author === "Test Author");
check("build buttons enabled with count", loaded.buildLabel.includes("120") && loaded.txtLabel.includes("120"));

await evaluate(`(() => {
  document.querySelector('#rangeFrom').value = '77';
  document.querySelector('#rangeTo').value = '100';
  document.querySelector('#selectRange').click();
})()`);
await sleep(300);
const ranged = await evaluate(`({
  checked: document.querySelectorAll('.chapter-row input:checked').length,
  selected: window.__webtoepubState.selected.size,
  first: [...window.__webtoepubState.selected].sort((a,b)=>a-b)[0],
  last: [...window.__webtoepubState.selected].sort((a,b)=>a-b).slice(-1)[0],
  label: document.querySelector('#selectedCount').textContent,
  buildLabel: document.querySelector('#buildBtn').textContent,
  txtLabel: document.querySelector('#saveTxtBtn').textContent,
})`);
console.log("ranged:", JSON.stringify(ranged));
check("range selected 24", ranged.checked === 24 && ranged.selected === 24, String(ranged.selected));
check("range first=77", ranged.first === 77, String(ranged.first));
check("range last=100", ranged.last === 100, String(ranged.last));
check("counts updated", ranged.buildLabel.includes("24") && ranged.txtLabel.includes("24"), `${ranged.buildLabel} / ${ranged.txtLabel}`);

await evaluate(`document.querySelector('#saveTxtBtn').click()`);
for (let i = 0; i < 40; i += 1) {
  await sleep(250);
  const done = await evaluate(`!!window.__buildRequest`);
  if (done) break;
}
const txtBuild = await evaluate(`({
  request: window.__buildRequest,
  save: window.__saveOptions,
  resultVisible: !document.querySelector('#resultCard').classList.contains('hidden'),
  resultPath: document.querySelector('#resultPath').textContent,
  resultMeta: document.querySelector('#resultMeta').textContent,
})`);
console.log("txt build:", JSON.stringify(txtBuild));
check("TXT request format", txtBuild.request?.format === "txt", txtBuild.request?.format);
check("TXT chapters count", txtBuild.request?.chapters?.length === 24, String(txtBuild.request?.chapters?.length));
check("TXT first/last", txtBuild.request?.chapters?.[0]?.index === 77 && txtBuild.request?.chapters?.[23]?.index === 100);
check("TXT save filter", txtBuild.save?.filters?.[0]?.extensions?.[0] === "txt");
check("TXT result card", txtBuild.resultVisible && txtBuild.resultPath.endsWith(".txt"), txtBuild.resultPath);

await evaluate(`(() => { window.__buildRequest = null; document.querySelector('#buildBtn').click(); })()`);
for (let i = 0; i < 40; i += 1) {
  await sleep(250);
  const done = await evaluate(`!!window.__buildRequest`);
  if (done) break;
}
const epubBuild = await evaluate(`({
  format: window.__buildRequest?.format,
  chapters: window.__buildRequest?.chapters?.length,
  path: document.querySelector('#resultPath').textContent,
})`);
console.log("epub build:", JSON.stringify(epubBuild));
check("EPUB request format", epubBuild.format === "epub", epubBuild.format);
check("EPUB chapters count", epubBuild.chapters === 24, String(epubBuild.chapters));
check("EPUB result path", epubBuild.path.endsWith(".epub"), epubBuild.path);

console.log("console errors:", consoleErrors.length ? consoleErrors : "none");
check("no console errors", consoleErrors.length === 0);

console.log(`\n${pass.length} passed, ${fail.length} failed`);
if (fail.length) {
  console.log("FAILURES:");
  for (const item of fail) console.log(" - " + item);
  process.exitCode = 1;
}
ws.close();
