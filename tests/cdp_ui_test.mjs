// End-to-end UI test over the WebView2 DevTools protocol.
// Requires the GUI to be running with --remote-debugging-port=9222.
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const CDP = "http://127.0.0.1:9222";
const FIXTURE = "http://127.0.0.1:8766/index.html";
const OUTPUT = join(process.cwd(), "out", "gui-test.epub");
mkdirSync(dirname(OUTPUT), { recursive: true });

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const targets = await (await fetch(`${CDP}/json/list`)).json();
const target = targets.find((entry) => entry.type === "page");
if (!target) throw new Error("no page target found");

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
    consoleErrors.push(
      message.params.exceptionDetails?.exception?.description ||
        message.params.exceptionDetails?.text
    );
  }
  if (message.method === "Runtime.consoleAPICalled" && message.params.type === "error") {
    consoleErrors.push(
      message.params.args.map((arg) => arg.value ?? arg.description ?? "").join(" ")
    );
  }
});

function send(method, params = {}) {
  const id = ++nextId;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
    setTimeout(() => {
      if (pending.has(id)) {
        pending.delete(id);
        reject(new Error(`CDP timeout: ${method}`));
      }
    }, 120000);
  });
}

async function evaluate(expression, awaitPromise = true) {
  const result = await send("Runtime.evaluate", {
    expression,
    awaitPromise,
    returnByValue: true,
    userGesture: true,
  });
  if (result.exceptionDetails) {
    throw new Error(
      result.exceptionDetails.exception?.description ||
        result.exceptionDetails.text ||
        "evaluate failed"
    );
  }
  return result.result.value;
}

await send("Runtime.enable");
await send("Page.enable");

const pass = [];
const fail = [];
function check(name, condition, detail = "") {
  if (condition) pass.push(name);
  else fail.push(`${name}${detail ? ` — ${detail}` : ""}`);
  console.log(`${condition ? "PASS" : "FAIL"} ${name}${detail ? ` — ${detail}` : ""}`);
}

// 1. Initial render / environment.
const initial = await evaluate(`(() => {
  const body = getComputedStyle(document.body);
  const app = getComputedStyle(document.querySelector('.app'));
  return {
    title: document.title,
    ready: document.readyState,
    tauri: !!window.__TAURI__,
    invoke: typeof window.__TAURI__?.core?.invoke,
    eventListen: typeof window.__TAURI__?.event?.listen,
    dialogSave: typeof window.__TAURI__?.dialog?.save,
    adapters: [...document.querySelectorAll('#adapter option')].map(o => o.value),
    bodyBg: body.backgroundColor,
    appColumns: app.gridTemplateColumns,
    viewport: [innerWidth, innerHeight],
    overflowX: document.documentElement.scrollWidth > document.documentElement.clientWidth + 1,
    emptyVisible: !document.querySelector('#emptyState').classList.contains('hidden'),
    dir: document.documentElement.dir,
  };
})()`);

console.log("initial:", JSON.stringify(initial));
check("window loads", initial.ready === "complete");
check("Tauri bridge available", initial.tauri && initial.invoke === "function");
check("progress event bridge", initial.eventListen === "function");
check("save dialog bridge", initial.dialogSave === "function");
check("adapters populated", initial.adapters.length >= 9, `${initial.adapters.length} options`);
check("dark background", /rgb\(6, 10, 17\)/.test(initial.bodyBg), initial.bodyBg);
check("RTL layout", initial.dir === "rtl");
check("no horizontal overflow", !initial.overflowX);
check("empty state shown", initial.emptyVisible);

// 2. Drive the Load flow through the real UI.
await evaluate(`(() => {
  const url = document.querySelector('#url');
  url.value = ${JSON.stringify(FIXTURE)};
  url.dispatchEvent(new Event('input', { bubbles: true }));
  document.querySelector('#delay').value = '0';
  document.querySelector('#loadBtn').click();
  return true;
})()`);

let loaded = null;
for (let attempt = 0; attempt < 120; attempt += 1) {
  await sleep(500);
  loaded = await evaluate(`(() => {
    const panel = document.querySelector('#chaptersPanel');
    return {
      hidden: panel.classList.contains('hidden'),
      rows: document.querySelectorAll('.chapter-row').length,
      status: document.querySelector('#status').textContent,
      busy: window.__webtoepubState.busy,
      title: document.querySelector('#bookTitle').value,
      author: document.querySelector('#bookAuthor').value,
      badge: document.querySelector('#adapterBadge').textContent,
      selected: document.querySelectorAll('.chapter-row input:checked').length,
      selectedLabel: document.querySelector('#selectedCount').textContent,
      metaHidden: document.querySelector('#metaCard').classList.contains('hidden'),
      firstTitle: document.querySelector('.chapter-title')?.textContent || '',
    };
  })()`);
  if (!loaded.hidden && loaded.rows > 0) break;
  if (!loaded.busy && loaded.status.includes("فشل")) break;
}

console.log("loaded:", JSON.stringify(loaded));
check("chapter panel visible", loaded && !loaded.hidden);
check("4 chapter rows", loaded?.rows === 4, String(loaded?.rows));
check("all chapters selected", loaded?.selected === 4, String(loaded?.selected));
check("metadata title", loaded?.title === "The Test Book", loaded?.title);
check("metadata author", loaded?.author === "Test Author", loaded?.author);
check("adapter badge", (loaded?.badge || "").includes("Generic"), loaded?.badge);
check("metadata card visible", loaded && !loaded.metaHidden);

// 3. Search filtering.
await evaluate(`(() => {
  const search = document.querySelector('#search');
  search.value = 'Mountain';
  search.dispatchEvent(new Event('input', { bubbles: true }));
})()`);
await sleep(300);
const filtered = await evaluate(
  `({ rows: document.querySelectorAll('.chapter-row').length, info: document.querySelector('#filterInfo').textContent })`
);
console.log("filtered:", JSON.stringify(filtered));
check("search filters to one row", filtered.rows === 1, String(filtered.rows));
check("filter info shown", filtered.info.includes("1"), filtered.info);

await evaluate(`(() => {
  const search = document.querySelector('#search');
  search.value = '';
  search.dispatchEvent(new Event('input', { bubbles: true }));
})()`);

// 4. Build through the real Tauri command + progress events.
const build = await evaluate(`(async () => {
  const state = window.__webtoepubState;
  const chapters = state.chapters.filter(c => state.selected.has(c.index));
  const started = performance.now();
  const result = await window.__TAURI__.core.invoke('build_epub', { req: {
    url: document.querySelector('#url').value,
    toc: null,
    parser: null,
    delay: 0,
    output: ${JSON.stringify(OUTPUT)},
    title: document.querySelector('#bookTitle').value,
    author: document.querySelector('#bookAuthor').value,
    language: document.querySelector('#bookLanguage').value || 'en',
    chapters,
    noImages: false,
    removeAuthorNotes: false,
    format: 'epub',
    resume: false,
    cookiesFile: null,
    cookieHeader: null,
    userAgent: null,
  }});
  return {
    result,
    ms: performance.now() - started,
    status: document.querySelector('#status').textContent,
    progress: document.querySelector('#progressPct').textContent,
    logLines: document.querySelectorAll('#log div').length,
  };
})()`);

console.log("build:", JSON.stringify(build));
check("build returned a path", Boolean(build?.result?.path), build?.result?.path);
check("build chapters count", build?.result?.chapters === 4, String(build?.result?.chapters));
check("build images count", build?.result?.images === 3, String(build?.result?.images));
check("progress events updated UI", build?.logLines > 0, String(build?.logLines));
check("status reflects success", (build?.status || "").includes("بنجاح"), build?.status);

// 5. Check DOM layout metrics that matter visually.
const layout = await evaluate(`(() => {
  const rect = (sel) => { const el = document.querySelector(sel); if (!el) return null; const r = el.getBoundingClientRect(); return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) }; };
  return {
    sidebar: rect('.sidebar'),
    main: rect('.main'),
    chapterList: rect('#chapterList'),
    footer: rect('.footer'),
    buildBtn: rect('#buildBtn'),
    buildDisabled: document.querySelector('#buildBtn').disabled,
    bodyFont: getComputedStyle(document.body).fontFamily,
    rowHeight: Math.round(document.querySelector('.chapter-row').getBoundingClientRect().height),
    scrollHeight: document.querySelector('#content').scrollHeight,
    clientHeight: document.querySelector('#content').clientHeight,
  };
})()`);
console.log("layout:", JSON.stringify(layout));
check("sidebar and main side by side", layout.sidebar && layout.main && layout.sidebar.x > layout.main.x);
check("chapter rows readable height", layout.rowHeight >= 30, String(layout.rowHeight));
check("footer visible", layout.footer && layout.footer.h > 0);
check("build button enabled after load", layout.buildDisabled === false);

// 6. Screenshot for manual inspection.
const screenshot = await send("Page.captureScreenshot", { format: "png" });
writeFileSync(
  join(process.cwd(), "screenshots", "gui-loaded.png"),
  Buffer.from(screenshot.data, "base64")
);

// 7. Report console errors.
console.log("console errors:", consoleErrors.length ? consoleErrors : "none");
check("no console errors", consoleErrors.length === 0);

console.log(`\n${pass.length} passed, ${fail.length} failed`);
if (fail.length) {
  console.log("FAILURES:");
  for (const item of fail) console.log(" - " + item);
  process.exitCode = 1;
}
ws.close();
