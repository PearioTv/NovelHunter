/* Novel Hunter — dark desktop UI */
"use strict";

const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;
const dialog = window.__TAURI__.dialog;

const $ = (selector) => document.querySelector(selector);

const state = {
  chapters: [],
  selected: new Set(),
  filter: "",
  busy: false,
  lastPath: null,
  lastReport: null,
  wtrLoginPoll: null,
  coverUrl: null,
  coverDataUrl: null,
  coverMime: null,
  coverBytes: 0,
};

// Exposed for automated UI tests (harmless in normal use).
window.__novelHunterState = state;
window.__webtoepubState = state; // legacy alias kept for existing UI tests

const els = {
  url: $("#url"),
  toc: $("#toc"),
  adapter: $("#adapter"),
  delay: $("#delay"),
  noImages: $("#noImages"),
  removeNotes: $("#removeNotes"),
  resumeDownload: $("#resumeDownload"),
  browserFallback: $("#browserFallback"),
  unlock: $("#unlock"),
  cookiesFile: $("#cookiesFile"),
  browseCookies: $("#browseCookies"),
  cookiesText: $("#cookiesText"),
  cookieHeader: $("#cookieHeader"),
  userAgent: $("#userAgent"),
  turnstileToken: $("#turnstileToken"),
  openChallenge: $("#openChallenge"),
  openWtrLogin: $("#openWtrLogin"),
  captureWtrCookies: $("#captureWtrCookies"),
  loadBtn: $("#loadBtn"),
  buildBtn: $("#buildBtn"),
  saveTxtBtn: $("#saveTxtBtn"),
  clearBtn: $("#clearBtn"),
  supportBtn: $("#supportBtn"),
  rangeFrom: $("#rangeFrom"),
  rangeTo: $("#rangeTo"),
  selectRange: $("#selectRange"),
  metaCard: $("#metaCard"),
  bookEmpty: $("#bookEmpty"),
  bookTitle: $("#bookTitle"),
  bookAuthor: $("#bookAuthor"),
  bookLanguage: $("#bookLanguage"),
  bookPublisher: $("#bookPublisher"),
  bookDescription: $("#bookDescription"),
  bookTags: $("#bookTags"),
  adapterBadge: $("#adapterBadge"),
  bookPosterTitle: $("#bookPosterTitle"),
  bookPosterAuthor: $("#bookPosterAuthor"),
  posterState: $("#posterState"),
  bookCover: $("#bookCover"),
  bookCoverFallback: $("#bookCoverFallback"),
  downloadCoverBtn: $("#downloadCoverBtn"),
  infoChapters: $("#infoChapters"),
  infoLocked: $("#infoLocked"),
  infoViews: $("#infoViews"),
  infoReaders: $("#infoReaders"),
  infoChars: $("#infoChars"),
  infoRating: $("#infoRating"),
  infoStatus: $("#infoStatus"),
  infoAdapter: $("#infoAdapter"),
  infoUrl: $("#infoUrl"),
  infoCover: $("#infoCover"),
  infoParser: $("#infoParser"),
  stagePoster: $("#stagePoster"),
  stagePosterImg: $("#stagePosterImg"),
  stageCoverBtn: $("#stageCoverBtn"),
  stageTitle: $("#stageTitle"),
  stageAuthor: $("#stageAuthor"),
  stageAdapter: $("#stageAdapter"),
  stageLang: $("#stageLang"),
  stageCoverChip: $("#stageCoverChip"),
  statChapters: $("#statChapters"),
  statSelected: $("#statSelected"),
  emptyState: $("#emptyState"),
  chaptersPanel: $("#chaptersPanel"),
  chapterList: $("#chapterList"),
  chapterCount: $("#chapterCount"),
  selectedCount: $("#selectedCount"),
  selectedCountFoot: $("#selectedCountFoot"),
  filterInfo: $("#filterInfo"),
  search: $("#search"),
  selectAll: $("#selectAll"),
  selectNone: $("#selectNone"),
  status: $("#status"),
  statusDot: $("#statusDot"),
  progressLabel: $("#progressLabel"),
  progressPct: $("#progressPct"),
  progressFill: $("#progressFill"),
  log: $("#log"),
  logClear: $("#logClear"),
  toast: $("#toast"),
  resultCard: $("#resultCard"),
  resultPath: $("#resultPath"),
  resultMeta: $("#resultMeta"),
  openFileBtn: $("#openFileBtn"),
  revealBtn: $("#revealBtn"),
  missingCard: $("#missingCard"),
  missingCount: $("#missingCount"),
  missingList: $("#missingList"),
  missingReport: $("#missingReport"),
  openReportBtn: $("#openReportBtn"),
  spinner: $("#loadBtn .spinner"),
  aboutBtn: $("#aboutBtn"),
  aboutOverlay: $("#aboutOverlay"),
  aboutClose: $("#aboutClose"),
  tabAbout: $("#tabAbout"),
  tabDonate: $("#tabDonate"),
  panelAbout: $("#panelAbout"),
  panelDonate: $("#panelDonate"),
  openTelegram: $("#openTelegram"),
  openTelegramDonate: $("#openTelegramDonate"),
  copyBinance: $("#copyBinance"),
  binanceId: $("#binanceId"),
  appVersion: $("#appVersion"),
  appVersionFoot: $("#appVersionFoot"),
  appVersionText: $("#appVersionText"),
  dockPanels: $("#dockPanels"),
  navItems: [...document.querySelectorAll(".nav-item[data-panel]")],
  panels: [...document.querySelectorAll(".panels > .panel")],
};

/* ------------------------------------------------------------------ */
/* Helpers                                                            */
/* ------------------------------------------------------------------ */

let toastTimer = null;
function toast(message, type = "") {
  const el = els.toast;
  el.textContent = message;
  el.className = `toast show ${type}`;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    el.className = "toast";
  }, 4200);
}

function formatError(error) {
  if (typeof error === "string") return error;
  if (error && error.message) return error.message;
  return String(error);
}

/* ------------------------------------------------------------------ */
/* Dock navigation, formatting, cover                                 */
/* ------------------------------------------------------------------ */

function setPanel(name) {
  for (const item of els.navItems) {
    item.classList.toggle("active", item.dataset.panel === name);
  }
  for (const panel of els.panels) {
    panel.classList.toggle("active", panel.id === `panel-${name}`);
  }
  if (els.dockPanels) els.dockPanels.scrollTop = 0;
}

const intFormat = new Intl.NumberFormat("en-US");

function formatInt(value) {
  return Number.isFinite(value) ? intFormat.format(value) : "—";
}

function formatCompact(value) {
  if (!Number.isFinite(value)) return "—";
  if (value >= 1_000_000_000) return `${(value / 1_000_000_000).toFixed(2).replace(/\.?0+$/, "")}B`;
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(2).replace(/\.?0+$/, "")}M`;
  if (value >= 1_000) return `${Math.round(value / 1_000)}K`;
  return intFormat.format(value);
}

function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function statusLabel(code) {
  switch ((code || "").toLowerCase()) {
    case "ongoing":
      return "مستمرة";
    case "completed":
      return "مكتملة";
    case "hiatus":
      return "متوقفة مؤقتًا";
    case "dropped":
      return "متروكة";
    default:
      return "غير معروفة";
  }
}

function mimeLabel(mime) {
  const value = (mime || "").toLowerCase();
  if (value.includes("jpeg") || value.includes("jpg")) return "JPEG";
  if (value.includes("png")) return "PNG";
  if (value.includes("webp")) return "WebP";
  if (value.includes("gif")) return "GIF";
  return value ? value.replace("image/", "").toUpperCase() : "—";
}

function mimeExtension(mime) {
  const value = (mime || "").toLowerCase();
  if (value.includes("png")) return "png";
  if (value.includes("webp")) return "webp";
  if (value.includes("gif")) return "gif";
  return "jpg";
}

function shortUrl(raw) {
  try {
    const parsed = new URL(raw);
    const path = parsed.pathname.replace(/\/$/, "");
    return `${parsed.host}${path}`;
  } catch (_) {
    return raw || "—";
  }
}

function coverFileName(extension) {
  const title = (els.bookTitle.value.trim() || "cover").replace(/[\\/:*?"<>|]/g, "_");
  return `${title.slice(0, 70) || "cover"}-cover.${extension}`;
}

function resetCover() {
  state.coverUrl = null;
  state.coverDataUrl = null;
  state.coverMime = null;
  state.coverBytes = 0;
  els.stagePoster.classList.add("hidden");
  els.stagePosterImg.removeAttribute("src");
  els.bookCover.classList.add("hidden");
  els.bookCover.removeAttribute("src");
  els.bookCoverFallback.classList.remove("hidden");
  els.downloadCoverBtn.disabled = true;
  els.stageCoverChip.classList.add("hidden");
  els.infoCover.textContent = "—";
}

async function loadCover(result) {
  state.coverUrl = result.coverUrl || null;
  state.coverDataUrl = null;
  state.coverMime = null;
  state.coverBytes = 0;
  els.stagePoster.classList.toggle("hidden", !state.coverUrl);
  els.stageCoverChip.classList.toggle("hidden", !state.coverUrl);
  els.downloadCoverBtn.disabled = !state.coverUrl;
  els.bookCoverFallback.textContent = (result.title || "NH").trim().slice(0, 2).toUpperCase() || "NH";
  els.bookCoverFallback.classList.remove("hidden");
  els.bookCover.classList.add("hidden");
  els.bookCover.removeAttribute("src");
  els.stagePosterImg.removeAttribute("src");
  els.infoCover.textContent = "—";
  if (!state.coverUrl) return;

  try {
    const cover = await invoke("fetch_cover", {
      req: {
        url: state.coverUrl,
        referer: els.url.value.trim() || null,
        cookiesFile: els.cookiesFile.value.trim() || null,
        cookiesText: els.cookiesText.value.trim() || null,
        cookieHeader: els.cookieHeader.value.trim() || null,
        userAgent: els.userAgent.value.trim() || null,
      },
    });
    state.coverDataUrl = cover.dataUrl;
    state.coverMime = cover.mime;
    state.coverBytes = cover.bytes;
    els.stagePosterImg.src = cover.dataUrl;
    els.bookCover.src = cover.dataUrl;
    els.bookCover.classList.remove("hidden");
    els.bookCoverFallback.classList.add("hidden");
    els.infoCover.textContent = `${mimeLabel(cover.mime)} · ${formatBytes(cover.bytes)}`;
  } catch (error) {
    // The CDN may refuse the request; fall back to the plain URL and let the
    // image element report its own failure.
    els.stagePosterImg.src = state.coverUrl;
    els.bookCover.src = state.coverUrl;
    els.bookCover.classList.remove("hidden");
    els.infoCover.textContent = "غير متوفر";
    appendLog(`تعذر جلب الغلاف: ${formatError(error)}`);
  }
}

async function downloadCover() {
  if (!state.coverUrl) {
    toast("لا يوجد غلاف لتحميله.", "error");
    return;
  }
  const extension = mimeExtension(state.coverMime);
  const output = await dialog.save({
    title: "حفظ الغلاف",
    defaultPath: coverFileName(extension),
    filters: [{ name: mimeLabel(state.coverMime), extensions: [extension] }],
  });
  if (!output) return;
  try {
    const saved = await invoke("save_cover", {
      req: {
        url: state.coverUrl,
        output,
        referer: els.url.value.trim() || null,
        cookiesFile: els.cookiesFile.value.trim() || null,
        cookiesText: els.cookiesText.value.trim() || null,
        cookieHeader: els.cookieHeader.value.trim() || null,
        userAgent: els.userAgent.value.trim() || null,
      },
    });
    toast(`تم حفظ الغلاف: ${saved}`, "success");
  } catch (error) {
    toast(`تعذر حفظ الغلاف: ${formatError(error)}`, "error");
  }
}

function setStatus(text, kind = "") {
  els.status.textContent = text;
  els.statusDot.className = "status-dot" + (kind ? ` ${kind}` : "");
}

function setProgress(percent, label) {
  const clamped = Math.max(0, Math.min(100, percent));
  els.progressFill.style.width = `${clamped}%`;
  els.progressPct.textContent = `${Math.round(clamped)}%`;
  if (label !== undefined) els.progressLabel.textContent = label;
}

function resetProgress() {
  setProgress(0, "لا توجد عملية جارية");
}

function appendLog(line) {
  if (!line) return;
  const div = document.createElement("div");
  div.textContent = line;
  els.log.appendChild(div);
  while (els.log.childNodes.length > 500) {
    els.log.removeChild(els.log.firstChild);
  }
  els.log.scrollTop = els.log.scrollHeight;
}

function setBusy(busy, message) {
  state.busy = busy;
  document.body.style.cursor = busy ? "progress" : "";
  els.loadBtn.disabled = busy;
  els.clearBtn.disabled = busy;
  els.saveTxtBtn.disabled = true;
  els.spinner.classList.toggle("hidden", !busy);
  els.loadBtn.querySelector(".btn-label").textContent = busy ? "جارٍ العمل…" : "جلب الفصول";
  syncBuildButton();
  if (message) setStatus(message, busy ? "busy" : "");
}

function syncBuildButton() {
  const disabled = state.busy || state.selected.size === 0 || state.chapters.length === 0;
  const count = state.selected.size;
  els.buildBtn.disabled = disabled;
  els.saveTxtBtn.disabled = disabled;
  els.buildBtn.textContent = state.busy ? "جارٍ الإنشاء…" : "إنشاء EPUB";
  els.saveTxtBtn.textContent = state.busy ? "جارٍ الحفظ…" : "حفظ TXT";
  els.selectedCount.textContent = `${count} محدد`;
  els.selectedCountFoot.textContent = String(count);
  els.statSelected.textContent = String(count);
  els.statChapters.textContent = String(state.chapters.length);
}

/* ------------------------------------------------------------------ */
/* Chapters                                                           */
/* ------------------------------------------------------------------ */

function filteredChapters() {
  const query = state.filter.trim().toLowerCase();
  if (!query) return state.chapters;
  return state.chapters.filter((chapter) => {
    return (
      chapter.title.toLowerCase().includes(query) ||
      String(chapter.index) === query ||
      chapter.url.toLowerCase().includes(query)
    );
  });
}

function renderChapters() {
  const list = filteredChapters();
  els.chapterList.innerHTML = "";
  const fragment = document.createDocumentFragment();

  for (const chapter of list) {
    const row = document.createElement("label");
    row.className = "chapter-row" + (state.selected.has(chapter.index) ? " selected" : "");
    row.dataset.index = String(chapter.index);

    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.checked = state.selected.has(chapter.index);
    checkbox.dataset.index = String(chapter.index);

    const number = document.createElement("span");
    number.className = "chapter-num";
    number.textContent = String(chapter.index).padStart(3, "0");

    const title = document.createElement("span");
    title.className = "chapter-title";
    title.textContent = chapter.title;
    title.title = chapter.title;
    // English chapter titles inside an RTL page: let the browser pick the
    // direction from the first strong character, so "Part 1!" keeps its
    // punctuation on the right side.
    title.dir = "auto";

    row.append(checkbox, number, title);
    fragment.appendChild(row);
  }

  if (list.length === 0) {
    const empty = document.createElement("div");
    empty.className = "hint";
    empty.style.padding = "18px";
    empty.textContent = "لا توجد فصول مطابقة لبحثك.";
    fragment.appendChild(empty);
  }

  els.chapterList.appendChild(fragment);
  els.chapterCount.textContent = String(state.chapters.length);
  els.filterInfo.textContent =
    state.filter && list.length !== state.chapters.length
      ? `عرض ${list.length} من ${state.chapters.length}`
      : "";
  syncBuildButton();
}

function toggleChapter(index, selected) {
  if (selected) state.selected.add(index);
  else state.selected.delete(index);
  const row = els.chapterList.querySelector(`.chapter-row[data-index="${index}"]`);
  if (row) row.classList.toggle("selected", selected);
  syncBuildButton();
}

els.chapterList.addEventListener("change", (event) => {
  const checkbox = event.target.closest("input[type='checkbox']");
  if (!checkbox) return;
  toggleChapter(Number(checkbox.dataset.index), checkbox.checked);
});

els.chapterList.addEventListener("click", (event) => {
  // Clicking the row (label) is handled by the checkbox; nothing extra needed.
  if (event.target.closest("input[type='checkbox']")) return;
});

els.search.addEventListener("input", () => {
  state.filter = els.search.value;
  renderChapters();
});

els.selectAll.addEventListener("click", () => {
  state.selected = new Set(state.chapters.map((chapter) => chapter.index));
  renderChapters();
});

els.selectNone.addEventListener("click", () => {
  state.selected.clear();
  renderChapters();
});

els.selectRange.addEventListener("click", () => {
  const total = state.chapters.length;
  if (total === 0) {
    toast("اجلب الفصول أولًا.", "error");
    return;
  }
  let from = Number.parseInt(els.rangeFrom.value, 10);
  let to = Number.parseInt(els.rangeTo.value, 10);
  if (!Number.isFinite(from)) from = 1;
  if (!Number.isFinite(to)) to = total;
  from = Math.max(1, Math.min(total, from));
  to = Math.max(1, Math.min(total, to));
  if (from > to) [from, to] = [to, from];

  state.selected = new Set();
  for (let index = from; index <= to; index += 1) {
    state.selected.add(index);
  }
  els.rangeFrom.value = String(from);
  els.rangeTo.value = String(to);
  renderChapters();
  toast(`تم تحديد الفصول من ${from} إلى ${to}`, "success");
});

/* ------------------------------------------------------------------ */
/* Metadata                                                           */
/* ------------------------------------------------------------------ */

function fillMetadata(result) {
  const title = result.title || "—";
  const author = result.author || "—";
  const chapters = result.chapters || [];
  const locked = chapters.filter(
    (chapter) => typeof chapter.url === "string" && chapter.url.includes("wtr_locked=1")
  ).length;

  els.metaCard.classList.remove("hidden");
  els.bookEmpty.classList.add("hidden");

  els.bookTitle.value = result.title || "";
  els.bookAuthor.value = result.author || "";
  els.bookLanguage.value = result.language || "en";
  els.bookPublisher.textContent = result.publisher || "—";
  els.bookDescription.value = result.description || "";
  els.bookDescription.dir = "auto";

  els.adapterBadge.textContent = result.adapter || "—";
  els.adapterBadge.title = result.adapter || "";
  els.bookPosterTitle.textContent = title;
  els.bookPosterTitle.title = title;
  els.bookPosterAuthor.textContent = author;
  els.bookPosterAuthor.title = author;
  els.posterState.textContent = `${formatInt(chapters.length)} فصلًا · ${statusLabel(result.status)}`;

  els.stageTitle.textContent = title;
  els.stageAuthor.textContent = author;
  els.stageAdapter.textContent = result.adapter || "";
  els.stageAdapter.classList.toggle("hidden", !result.adapter);
  els.stageLang.textContent = (result.language || "").toUpperCase();
  els.stageLang.classList.toggle("hidden", !result.language);

  els.infoChapters.textContent = formatInt(chapters.length);
  els.infoLocked.textContent = formatInt(locked);
  els.infoViews.textContent = formatCompact(result.views);
  els.infoReaders.textContent = formatInt(result.readers);
  els.infoChars.textContent = formatCompact(result.chars);
  const rating = Number(result.rating);
  els.infoRating.textContent = Number.isFinite(rating) ? rating.toFixed(1) : "—";
  els.infoRating.title = Number.isFinite(Number(result.ratingCount))
    ? `${formatInt(Number(result.ratingCount))} تقييمًا`
    : "";
  els.infoStatus.textContent = statusLabel(result.status);
  els.infoAdapter.textContent = result.adapter || "—";
  els.infoUrl.textContent = shortUrl(els.url.value.trim());
  els.infoUrl.title = els.url.value.trim();
  els.infoParser.textContent = els.adapter.value || "تلقائي";

  els.bookTags.innerHTML = "";
  for (const subject of result.subjects || []) {
    const tag = document.createElement("span");
    tag.className = "tag";
    tag.textContent = subject;
    els.bookTags.appendChild(tag);
  }

  loadCover(result);
}

/* ------------------------------------------------------------------ */
/* Load / build                                                       */
/* ------------------------------------------------------------------ */

function delayValue() {
  const raw = els.delay.value.trim();
  if (raw === "") return null;
  const value = Number(raw);
  return Number.isFinite(value) && value >= 0 ? value : null;
}

async function loadChapters() {
  const url = els.url.value.trim();
  if (!url) {
    toast("أدخل رابط الرواية أو صفحة الفهرس أولًا.", "error");
    els.url.focus();
    return;
  }
  if (state.busy) return;

  state.chapters = [];
  state.selected.clear();
  state.lastPath = null;
  els.resultCard.classList.add("hidden");
  els.chaptersPanel.classList.add("hidden");
  els.metaCard.classList.add("hidden");
  els.bookEmpty.classList.remove("hidden");
  resetCover();
  els.log.innerHTML = "";
  resetProgress();

  setBusy(true, "جارٍ تحليل الصفحة وجلب قائمة الفصول…");
  setProgress(0, "جارٍ جلب الفهرس…");

  try {
    const result = await invoke("load_chapters", {
      req: {
        url,
        toc: els.toc.value.trim() || null,
        parser: els.adapter.value || null,
        delay: delayValue(),
        cookiesFile: els.cookiesFile.value.trim() || null,
        cookiesText: els.cookiesText.value.trim() || null,
        cookieHeader: els.cookieHeader.value.trim() || null,
        userAgent: els.userAgent.value.trim() || null,
        turnstileToken: els.turnstileToken.value.trim() || null,
        browserFallback: els.browserFallback.checked,
      },
    });

    state.chapters = result.chapters || [];
    state.selected = new Set(state.chapters.map((chapter) => chapter.index));

    fillMetadata(result);
    els.emptyState.classList.add("hidden");
    els.chaptersPanel.classList.remove("hidden");
    els.resultCard.classList.add("hidden");
    renderChapters();
    setPanel("book");
    setProgress(100, "تم جلب الفصول — اختر الفصول ثم أنشئ الكتاب");
    setStatus(
      `تم العثور على ${state.chapters.length} فصلاً عبر ${result.adapter}`,
      "ok"
    );
    toast(`تم جلب ${state.chapters.length} فصلاً بنجاح`, "success");
    saveSettings();
  } catch (error) {
    setStatus(formatError(error), "err");
    setProgress(0, "فشل جلب الفصول");
    toast(formatError(error), "error");
  } finally {
    setBusy(false);
    syncBuildButton();
  }
}

async function pickSavePath(defaultName, filterName, extension) {
  try {
    const path = await dialog.save({
      title: "حفظ الكتاب",
      defaultPath: defaultName,
      filters: [{ name: filterName, extensions: [extension] }],
    });
    return path;
  } catch (error) {
    toast(`تعذر فتح نافذة الحفظ: ${formatError(error)}`, "error");
    return null;
  }
}

function renderMissing(result) {
  const failed = result.failed || [];
  els.missingCard.classList.toggle("hidden", failed.length === 0);
  state.lastReport = failed.length ? result.report || null : null;
  if (failed.length === 0) return;
  els.missingCount.textContent = failed.length;
  els.missingList.innerHTML = "";
  for (const item of failed) {
    const li = document.createElement("li");
    const num = document.createElement("b");
    num.textContent = `#${item.index}`;
    li.append(num, document.createTextNode(` ${item.title || ""}`));
    // The reason (challenge, sign-in, locked…) on hover, full text in the report.
    li.title = item.message || "";
    els.missingList.append(li);
  }
  els.missingReport.textContent = result.report ? `التقرير: ${result.report}` : "";
  els.missingReport.title = result.report || "";
}

async function buildBook(format = "epub") {
  if (state.busy) return;
  const isTxt = format === "txt";
  const selected = state.chapters.filter((chapter) => state.selected.has(chapter.index));
  if (selected.length === 0) {
    toast("حدد فصلًا واحدًا على الأقل.", "error");
    return;
  }
  const unlock = els.unlock.value;
  if (unlock) {
    const confirmed = window.confirm(
      "سيستخدم هذا الخيار رصيد تذاكر حسابك على WTR-Lab وقد يخصم تذاكر مقابل فتح الفصول. يُطبع الرصيد والتكلفة في السجل قبل الخصم. هل تريد المتابعة؟"
    );
    if (!confirmed) return;
  }
  const url = els.url.value.trim();
  const title = els.bookTitle.value.trim() || "book";
  const safeName = title.replace(/[\\/:*?"<>|]/g, "_").slice(0, 80) || "book";

  const extension = isTxt ? "txt" : "epub";
  const output = await pickSavePath(
    `${safeName}.${extension}`,
    isTxt ? "Text" : "EPUB",
    extension
  );
  if (!output) return;

  els.resultCard.classList.add("hidden");
  els.missingCard.classList.add("hidden");
  els.log.innerHTML = "";
  resetProgress();
  setBusy(
    true,
    isTxt
      ? "جارٍ تنزيل الفصول وحفظها بصيغة TXT…"
      : "جارٍ تنزيل الفصول وبناء ملف EPUB…"
  );
  setProgress(0, `0 من ${selected.length}`);

  try {
    const result = await invoke("build_epub", {
      req: {
        url,
        toc: els.toc.value.trim() || null,
        parser: els.adapter.value || null,
        delay: delayValue(),
        output,
        title: els.bookTitle.value.trim() || "Unknown",
        author: els.bookAuthor.value.trim() || "Unknown",
        language: els.bookLanguage.value.trim() || "en",
        chapters: selected,
        noImages: els.noImages.checked,
        removeAuthorNotes: els.removeNotes.checked,
        format: extension,
        resume: els.resumeDownload.checked,
        cookiesFile: els.cookiesFile.value.trim() || null,
        cookiesText: els.cookiesText.value.trim() || null,
        cookieHeader: els.cookieHeader.value.trim() || null,
        userAgent: els.userAgent.value.trim() || null,
        turnstileToken: els.turnstileToken.value.trim() || null,
        browserFallback: els.browserFallback.checked,
        unlock: unlock || null,
      },
    });

    state.lastPath = result.path;
    els.resultCard.classList.remove("hidden");
    els.resultPath.textContent = result.path;
    els.resultPath.title = result.path;
    els.resultMeta.textContent = isTxt
      ? `${result.chapters} فصلاً • ${result.seconds.toFixed(1)} ثانية`
      : `${result.chapters} فصلاً • ${result.images} صورة • ${result.seconds.toFixed(1)} ثانية`;
    els.resultCard.scrollIntoView({ behavior: "smooth", block: "nearest" });
    renderMissing(result);
    const missing = (result.failed || []).length;
    setStatus(
      missing
        ? `تم إنشاء الملف، لكن ${missing} فصلًا لم يُنزَّل (التفاصيل في السجل)`
        : isTxt
          ? "تم حفظ ملف TXT بنجاح"
          : "تم إنشاء الكتاب بنجاح",
      missing ? "warn" : "ok"
    );
    setProgress(100, "اكتمل");
    if (missing) {
      toast(
        `اكتمل الملف، لكن ${missing} فصلًا لم يُنزَّل ولم يُدرج فيه — راجع التقرير`,
        "error"
      );
    } else {
      toast(isTxt ? "تم حفظ ملف TXT بنجاح 🎉" : "تم إنشاء ملف EPUB بنجاح 🎉", "success");
    }
    appendLog(`${isTxt ? "TXT" : "EPUB"}: ${result.path}`);
  } catch (error) {
    els.missingCard.classList.add("hidden");
    setStatus(formatError(error), "err");
    toast(formatError(error), "error");
    appendLog(`ERROR: ${formatError(error)}`);
  } finally {
    setBusy(false);
    syncBuildButton();
  }
}

/* ------------------------------------------------------------------ */
/* Progress events                                                    */
/* ------------------------------------------------------------------ */

async function registerProgressListener() {
  await listen("progress", (event) => {
    const payload = event.payload || {};
    switch (payload.kind) {
      case "log":
        appendLog(payload.message);
        break;
      case "chapterStarted": {
        const pct = payload.total ? ((payload.index - 1) / payload.total) * 100 : 0;
        setProgress(pct, `تنزيل ${payload.index} من ${payload.total}: ${payload.title}`);
        setStatus(`تنزيل الفصل ${payload.index}/${payload.total}`, "busy");
        break;
      }
      case "chapterDone": {
        const pct = payload.total ? (payload.index / payload.total) * 100 : 0;
        setProgress(pct, `اكتمل ${payload.index} من ${payload.total}`);
        appendLog(
          `${payload.ok ? "✓" : "✗"} ${payload.index}/${payload.total}` +
            (payload.ok ? "" : ` — ${payload.message}`)
        );
        break;
      }
      case "finished":
        if (payload.path) {
          setStatus("تم إنشاء الكتاب بنجاح", "ok");
        }
        break;
      default:
        break;
    }
  });
}

/* ------------------------------------------------------------------ */
/* About / Donation                                                   */
/* ------------------------------------------------------------------ */

const TELEGRAM_URL = "https://t.me/Dowge";
const BINANCE_ID = "874790493";
const FALLBACK_VERSION = "1.0.29";

function setAboutTab(name) {
  const donate = name === "donate";
  els.tabAbout.classList.toggle("active", !donate);
  els.tabDonate.classList.toggle("active", donate);
  els.tabAbout.setAttribute("aria-selected", String(!donate));
  els.tabDonate.setAttribute("aria-selected", String(donate));
  els.panelAbout.classList.toggle("hidden", donate);
  els.panelDonate.classList.toggle("hidden", !donate);
}

function openAbout(tab = "about") {
  setAboutTab(tab);
  els.aboutOverlay.classList.remove("hidden");
  els.aboutClose.focus();
}

function closeAbout() {
  els.aboutOverlay.classList.add("hidden");
  els.aboutBtn.focus();
}

async function loadAppVersion() {
  let version = FALLBACK_VERSION;
  try {
    const api = window.__TAURI__ && window.__TAURI__.app;
    if (api && typeof api.getVersion === "function") {
      version = await api.getVersion();
    }
  } catch (_) {
    /* fall back to the compiled-in default */
  }
  els.appVersion.textContent = version;
  els.appVersionFoot.textContent = version;
  if (els.appVersionText) els.appVersionText.textContent = version;
}

async function copyText(text) {
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch (_) {
    /* fall back to execCommand below */
  }
  try {
    const scratch = document.createElement("textarea");
    scratch.value = text;
    scratch.setAttribute("readonly", "");
    scratch.style.position = "fixed";
    scratch.style.top = "-1000px";
    scratch.style.opacity = "0";
    document.body.appendChild(scratch);
    scratch.select();
    const ok = document.execCommand("copy");
    scratch.remove();
    return ok;
  } catch (_) {
    return false;
  }
}

/* ------------------------------------------------------------------ */
/* Settings / lifecycle                                               */
/* ------------------------------------------------------------------ */

const STORAGE_KEY = "novelhunter.settings.v1";
const LEGACY_STORAGE_KEY = "webtoepub.settings.v1";

function saveSettings() {
  try {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({
        url: els.url.value,
        toc: els.toc.value,
        adapter: els.adapter.value,
        delay: els.delay.value,
        noImages: els.noImages.checked,
        removeNotes: els.removeNotes.checked,
        resumeDownload: els.resumeDownload.checked,
        browserFallback: els.browserFallback.checked,
        unlock: els.unlock.value,
        cookiesFile: els.cookiesFile.value,
        cookiesText: els.cookiesText.value,
        cookieHeader: els.cookieHeader.value,
        userAgent: els.userAgent.value,
        turnstileToken: els.turnstileToken.value,
      })
    );
  } catch (_) {
    /* ignore */
  }
}

function restoreSettings() {
  try {
    const current = localStorage.getItem(STORAGE_KEY);
    const raw = current || localStorage.getItem(LEGACY_STORAGE_KEY);
    if (!raw) return;
    const settings = JSON.parse(raw);
    els.url.value = settings.url || "";
    els.toc.value = settings.toc || "";
    els.delay.value = settings.delay || "800";
    els.noImages.checked = Boolean(settings.noImages);
    els.removeNotes.checked = Boolean(settings.removeNotes);
    els.resumeDownload.checked = settings.resumeDownload !== false;
    els.browserFallback.checked = settings.browserFallback !== false;
    els.unlock.value = settings.unlock || "";
    els.cookiesFile.value = settings.cookiesFile || "";
    els.cookiesText.value = settings.cookiesText || "";
    els.cookieHeader.value = settings.cookieHeader || "";
    els.userAgent.value = settings.userAgent || "";
    els.turnstileToken.value = settings.turnstileToken || "";
    // The site adapter is never restored: a stale choice (e.g. "generic" left
    // from a previous test) would find far fewer chapters than the site has.
    els.adapter.value = "";
    // Migrate the settings written by the old WebToEpub build.
    if (!current) saveSettings();
  } catch (_) {
    /* ignore */
  }
}

async function populateAdapters() {
  try {
    const adapters = await invoke("list_adapters");
    for (const adapter of adapters) {
      const option = document.createElement("option");
      option.value = adapter.id;
      option.textContent = `${adapter.label} (${adapter.id})`;
      els.adapter.appendChild(option);
    }
  } catch (error) {
    appendLog(`تعذر تحميل قائمة المحللات: ${formatError(error)}`);
  }
}

function clearAll() {
  state.chapters = [];
  state.selected.clear();
  state.filter = "";
  state.lastPath = null;
  state.lastReport = null;
  els.chapterList.innerHTML = "";
  els.search.value = "";
  els.metaCard.classList.add("hidden");
  els.bookEmpty.classList.remove("hidden");
  els.chaptersPanel.classList.add("hidden");
  els.resultCard.classList.add("hidden");
  els.missingCard.classList.add("hidden");
  els.emptyState.classList.remove("hidden");
  els.log.innerHTML = "";
  resetCover();
  els.stageTitle.textContent = "Novel Hunter";
  els.stageAuthor.textContent = "ألصق رابط الرواية في الشريط الجانبي للبدء";
  els.stageAdapter.classList.add("hidden");
  els.stageLang.classList.add("hidden");
  els.posterState.textContent = "جاهزة للتصدير";
  resetProgress();
  setStatus("جاهز للبدء");
  setPanel("source");
  syncBuildButton();
}

/* ------------------------------------------------------------------ */
/* Wiring                                                             */
/* ------------------------------------------------------------------ */

els.loadBtn.addEventListener("click", loadChapters);
els.buildBtn.addEventListener("click", () => buildBook("epub"));
els.saveTxtBtn.addEventListener("click", () => buildBook("txt"));
els.clearBtn.addEventListener("click", clearAll);
els.url.addEventListener("keydown", (event) => {
  if (event.key === "Enter") loadChapters();
});
for (const input of [els.url, els.toc, els.adapter, els.delay, els.noImages, els.removeNotes, els.resumeDownload, els.browserFallback, els.unlock, els.cookiesFile, els.cookiesText, els.cookieHeader, els.userAgent, els.turnstileToken]) {
  input.addEventListener("change", saveSettings);
}

els.browseCookies.addEventListener("click", async () => {
  try {
    const selected = await dialog.open({
      title: "اختر ملف الكوكيز (cookies.txt)",
      multiple: false,
      filters: [{ name: "Cookies", extensions: ["txt", "json"] }],
    });
    const path = Array.isArray(selected) ? selected[0] : selected;
    if (typeof path === "string" && path) {
      els.cookiesFile.value = path;
      saveSettings();
    }
  } catch (error) {
    toast(formatError(error), "error");
  }
});

els.openChallenge.addEventListener("click", async () => {
  const story = els.url.value.trim();
  let url = "https://wtr-lab.com/en/profile/challenge";
  if (story) {
    url += `?return_url=${encodeURIComponent(story)}`;
  }
  try {
    await invoke("open_wtr_login", { url });
    toast("أكمل تحدي Cloudflare داخل النافذة. سيلتقط البرنامج الكوكيز تلقائيًا بعد ذلك.", "ok");
    // Keep polling for three minutes: the challenge may finish after the
    // session cookie already exists, and `cf_clearance` is replaced then.
    startWtrCookiePolling({ stopOnSignIn: false, durationMs: 180000 });
  } catch (error) {
    toast(formatError(error), "error");
  }
});

function applyWtrCookies(result) {
  if (!result || !result.cookie) return false;
  els.cookieHeader.value = result.cookie;
  // The embedded window uses the downloader's User-Agent, so leaving this
  // empty keeps `cf_clearance` valid.
  els.userAgent.value = "";
  saveSettings();
  return Boolean(result.signedIn);
}

function stopWtrCookiePolling() {
  if (state.wtrLoginPoll) clearInterval(state.wtrLoginPoll);
  state.wtrLoginPoll = null;
}

/// Read cookies from the in-app WTR-Lab window every two seconds.  With
/// `stopOnSignIn` the loop ends as soon as the session cookie appears; without
/// it (challenge flow) it keeps updating `cf_clearance` until the deadline.
function startWtrCookiePolling({ stopOnSignIn, durationMs }) {
  stopWtrCookiePolling();
  const deadline = Date.now() + durationMs;
  let misses = 0;
  state.wtrLoginPoll = setInterval(async () => {
    try {
      const result = await invoke("capture_wtr_cookies");
      misses = 0;
      const signedIn = applyWtrCookies(result);
      if (signedIn && stopOnSignIn) {
        stopWtrCookiePolling();
        toast("تم التقاط كوكيز الجلسة تلقائيًا. يمكنك إغلاق النافذة وإكمال التنزيل.", "ok");
        return;
      }
      if (Date.now() > deadline) {
        stopWtrCookiePolling();
        if (result.cookie) {
          toast("تم تحديث الكوكيز. أعد محاولة التنزيل الآن.", "ok");
        }
      }
    } catch (_) {
      // The window may still be opening, or the user closed it.
      misses += 1;
      if (misses >= 8) stopWtrCookiePolling();
    }
  }, 2000);
}

els.captureWtrCookies.addEventListener("click", async () => {
  try {
    const result = await invoke("capture_wtr_cookies");
    if (!result.cookie) {
      toast("لم يتم العثور على كوكيز بعد. سجّل الدخول في النافذة ثم أعد المحاولة.", "error");
      return;
    }
    applyWtrCookies(result);
    toast(
      `تم التقاط ${result.cookieNames.length} كوكي${result.signedIn ? " (جلسة مسجّلة)" : ""}.`,
      "ok"
    );
  } catch (error) {
    toast(formatError(error), "error");
  }
});

els.openWtrLogin.addEventListener("click", async () => {
  try {
    await invoke("open_wtr_login", { url: null });
    toast("سجّل الدخول في النافذة الجديدة. سيلتقط البرنامج الكوكيز تلقائيًا بعد الدخول.", "ok");
    startWtrCookiePolling({ stopOnSignIn: true, durationMs: 300000 });
  } catch (error) {
    toast(formatError(error), "error");
  }
});

els.logClear.addEventListener("click", () => {
  els.log.innerHTML = "";
});

for (const item of els.navItems) {
  item.addEventListener("click", () => setPanel(item.dataset.panel));
}

els.supportBtn.addEventListener("click", () => openAbout("donate"));
els.stageCoverBtn.addEventListener("click", downloadCover);
els.downloadCoverBtn.addEventListener("click", downloadCover);
els.bookCover.addEventListener("error", () => {
  els.bookCover.classList.add("hidden");
  els.bookCoverFallback.classList.remove("hidden");
});
els.stagePosterImg.addEventListener("error", () => {
  els.stagePoster.classList.add("hidden");
});
els.bookTitle.addEventListener("input", () => {
  const title = els.bookTitle.value.trim() || "—";
  els.bookPosterTitle.textContent = title;
  els.stageTitle.textContent = title;
});
els.bookAuthor.addEventListener("input", () => {
  const author = els.bookAuthor.value.trim() || "—";
  els.bookPosterAuthor.textContent = author;
  els.stageAuthor.textContent = author;
});

/* About / Donation wiring */
els.aboutBtn.addEventListener("click", () => openAbout("about"));
els.aboutClose.addEventListener("click", closeAbout);
els.tabAbout.addEventListener("click", () => setAboutTab("about"));
els.tabDonate.addEventListener("click", () => setAboutTab("donate"));
els.aboutOverlay.addEventListener("click", (event) => {
  if (event.target === els.aboutOverlay) closeAbout();
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !els.aboutOverlay.classList.contains("hidden")) {
    closeAbout();
  }
});

els.openTelegram.addEventListener("click", async () => {
  try {
    await invoke("open_browser", { url: TELEGRAM_URL });
  } catch (error) {
    toast(formatError(error), "error");
  }
});

els.openTelegramDonate.addEventListener("click", async () => {
  try {
    await invoke("open_browser", { url: TELEGRAM_URL });
  } catch (error) {
    toast(formatError(error), "error");
  }
});

els.copyBinance.addEventListener("click", async () => {
  const ok = await copyText(BINANCE_ID);
  if (ok) {
    els.copyBinance.textContent = "تم النسخ ✓";
    toast("تم نسخ معرّف Binance.", "success");
    setTimeout(() => {
      els.copyBinance.textContent = "نسخ المعرّف";
    }, 1800);
  } else {
    toast("تعذّر النسخ التلقائي. حدّد المعرّف وانسخه يدويًا.", "error");
  }
});

els.openFileBtn.addEventListener("click", async () => {
  if (!state.lastPath) return;
  try {
    await invoke("open_file", { path: state.lastPath });
  } catch (error) {
    toast(formatError(error), "error");
  }
});

els.revealBtn.addEventListener("click", async () => {
  if (!state.lastPath) return;
  try {
    await invoke("reveal_path", { path: state.lastPath });
  } catch (error) {
    toast(formatError(error), "error");
  }
});

els.openReportBtn.addEventListener("click", async () => {
  if (!state.lastReport) return;
  try {
    await invoke("open_file", { path: state.lastReport });
  } catch (error) {
    toast(formatError(error), "error");
  }
});

(async function init() {
  restoreSettings();
  await loadAppVersion();
  await populateAdapters();
  await registerProgressListener();
  syncBuildButton();
})();
