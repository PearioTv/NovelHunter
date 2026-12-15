<div align="center">

<img src="icons/128x128@2x.png" width="112" alt="Novel Hunter" />

# Novel Hunter

**حوّل أي رواية على الويب إلى كتاب EPUB 3 احترافي — بنقرة واحدة.**

تطبيق سطح مكتب عربي الواجهة، مكتوب من الصفر بلغة **Rust**، بلا متصفح خارجي، بلا Node، وبلا أي سكربت غريب.
محرّك HTML/CSS خاص، جامع صور، ومولّد EPUB مكتوب يدويًا — كل ذلك داخل ملف تنفيذي واحد صغير.

[![Latest release](https://img.shields.io/github/v/release/PearioTv/NovelHunter?style=for-the-badge&color=2ea44f)](https://github.com/PearioTv/NovelHunter/releases/latest)
[![License: MIT](https://img.shields.io/github/license/PearioTv/NovelHunter?style=for-the-badge&color=blue)](LICENSE)
[![Platform](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?style=for-the-badge&logo=windows&logoColor=white)]()
[![Rust](https://img.shields.io/badge/Rust-1.90%2B-CE422B?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?style=for-the-badge&logo=tauri&logoColor=white)](https://tauri.app)

[العربية](README.md) · [English](README.en.md) · [التحميل](#التحميل) · [المزايا](#المزايا) · [الواجهة](#الواجهة-الرسومية) · [سطر الأوامر](#سطر-الأوامر)

</div>

![واجهة Novel Hunter](screenshots/gui-loaded.png)

---

## المزايا

**لماذا Novel Hunter؟** معظم أدوات تحويل الروايات إضافات متصفح هشّة، أو سكربتات Python تحتاج بيئة كاملة. Novel Hunter شيء آخر:

| | |
| :-- | :-- |
| **محرك واحد مكتوب بـ Rust** | لا متصفح، لا JavaScript، لا Node. محرّك DOM وCSS ومولّد EPUB مكتوبة يدويًا داخل التطبيق. |
| **14 محلّلًا لمواقع الروايات** | من Royal Road وArchive of Our Own إلى WTR-Lab وMadara — مع محرّك عام يعمل على أي موقع آخر. |
| **ذكاء في الترقيم** | يفهم أن `Chapter 1430 - 630` فصل واحد لا اثنان، ويكمل الترقيم حتى في الفصول بلا رقم. |
| **تجاوز فحص Cloudflare تلقائيًا** | عبر **محرك WebView2 المدمج في البرنامج نفسه** — نافذة غير مرئية تمامًا، بلا Edge ولا Chrome. |
| **كتاب نظيف دائمًا** | الفصول الفاشلة لا تظهر كنص بديل: تُستبعد، ويُكتب تقرير مفصّل بجانب الكتاب. |
| **EPUB 3 قياسي** | مُتحقَّق منه بـ **EPUBCheck 5.2.1**: `0 أخطاء / 0 تحذيرات`. |
| **واجهة عائمة جديدة** | شريط جانبي زجاجي بأربع تبويبات، غلاف الرواية مع زر تحميله، وبيانات الكتاب وإحصاءاته مأخوذة من الموقع مباشرة. |

> **الفكرة:** استلهمنا مفهوم إضافة WebToEpub الشهيرة، لكن أعدنا بناءه من الصفر كتطبيق مستقل — لا علاقة رسمية بين المشروعين.

---

## التحميل

النسخة الجاهزة من صفحة **Releases**:

**https://github.com/PearioTv/NovelHunter/releases/latest**

| الملف | الوصف |
| :-- | :-- |
| `NovelHunter.exe` | **الواجهة الرسومية** — المسار الموصى به |
| `NovelHunter-cli.exe` | نسخة **سطر الأوامر** للأتمتة والمهام المتقدمة |
| `NovelHunter.ico` | أيقونة التطبيق |
| `README-ar.md` | هذا الدليل |
| `WebView2Loader.dll` | مطلوب فقط لنسخة البناء GNU (مضمّن في الحزمة) |

**المتطلبات:** Windows 10/11 + محرك **WebView2** (مثبّت افتراضيًا في Windows 11، ومجاني من Microsoft).

لا يحتاج التطبيق تثبيتًا: فكّ الضغط وشغّل `NovelHunter.exe`. ولا يُرسل أي تتبّع أو إحصاءات استخدام إلى أي خادم.

---

## الواجهة الرسومية

1. الصق **رابط الرواية** أو **رابط الفهرس** في تبويب **«المصدر»** على يمين النافذة.
2. اضغط **«جلب الفصول»** — يتعرّف البرنامج على الموقع تلقائيًا ويعرض كل الفصول.
3. عدّل **العنوان / المؤلف / اللغة** من تبويب **«بيانات الكتاب»** إن أردت، أو ابحث عن فصول بعينها وألغِ ما لا تريده.
4. استخدم **«تحديد نطاق»** لاختيار مثلًا الفصول 77–100 دفعة واحدة.
5. اضغط **«إنشاء EPUB»** أو **«حفظ TXT»** واختر مكان الحفظ.

<div align="center">
<img src="screenshots/gui-options.png" width="49%" alt="الخيارات المتقدمة" />
<img src="screenshots/about-dialog.png" width="49%" alt="نافذة حول البرنامج" />
</div>

### خيارات متقدمة

- **رابط الفهرس** — عندما تختلف صفحة الرواية عن صفحة قائمة الفصول.
- **الفهارس المقسّمة** — يتابع البرنامج `?page=2`، `?paged=2`، `?toc=2`، `/page/2/`، `/2/`، وقوائم `<select>`، وروابط «التالي» حتى يجمع كل الفصول.
- **المُحلّل** — فرض محرّك موقع معيّن بدل الاكتشاف التلقائي.
- **التأخير بين الطلبات** — لطيف مع المواقع (افتراضي 800 مللي ثانية، وWTR-Lab يفرض 1200).
- **تجاهل الصور** و**حذف ملاحظات المؤلف**.
- **استئناف التنزيل** — تُحفظ الفصول المنزّلة بجانب الكتاب، فإعادة التشغيل تكمل من حيث توقفت.
- **الصور** — تُضمَّن الصيغ المدعومة فقط (JPEG/PNG/GIF/WebP/SVG)، وأي صيغة أخرى تُتجاهل بدل أن تُفسد الملف.

### ملف TXT

يبدأ مباشرة بالفصل الأول: بلا تعريف بالرواية ولا ترقيم من البرنامج — كل فصل بعنوانه الحقيقي ورقمه الصحيح فقط.

### عدد الفصول مطابق للرواية

- يجمع فقط روابط الفصول التابعة لصفحة الرواية نفسها (`/novel/<slug>/chapter-…`)، فلا تتسرّب فصول روايات أخرى من قوائم «أحدث الفصول».
- كل فصل يُحتسب مرة واحدة بحسب رقمه، حتى لو أعاد الموقع الصفحة الأخيرة عند تجاوز النهاية.
- إذا أعلن الموقع العدد الإجمالي (`data-total-chapters`) يتوقف الجلب عنده.

### التعرف الذكي على رقم الفصل

| العنوان كما يصل من الموقع | ما يُعرض في الكتاب |
| :-- | :-- |
| `Chapter 1430 - 630: Hongmeng Purple Qi Emerges! (Part 2)` | `Chapter 1430: Hongmeng Purple Qi Emerges! (Part 2)` |
| `Chapter 1429: Chapter 630: The Emergence of Hongmeng Purple Qi!` | `Chapter 1429: The Emergence of Hongmeng Purple Qi!` |
| `Chapter 494 - 493: Youth Performing Arts Department` | `Chapter 494: Youth Performing Arts Department` |

القاعدة: أول رقم بعد كلمة `Chapter` (أو «فصل») هو رقم الفصل، وأي رقم آخر بين `-` و`:` أو بعد كلمة مكررة يُحذف. وإذا كان العنوان بلا رقم (`Prologue`، `Side Story 3`) يتابع الترقيم من الفصل السابق.

### حول البرنامج والتبرّع

- زر **«حول»** يعرض وصفًا مختصرًا ورقم الإصدار ووسائل التواصل.
- تبويب **«التبرّع والدعم»** يعرض معرّف Binance: **874790493** مع زر نسخ. التبرّع اختياري تمامًا.

<img src="screenshots/about-donate.png" width="60%" alt="تبويب التبرّع والدعم" />

---

## محرك WebView2 المدمج

المواقع المحمية بـ Cloudflare لا تسمح لأي عميل HTTP عادي بتنفيذ سكربت التحدي. الحل في Novel Hunter **داخل التطبيق نفسه**:

- **لا Edge ولا Chrome ولا متصفح خارجي.** يعرض البرنامج صفحة الفصل في **نافذة WebView2 ثانية تابعة للتطبيق** — نفس المحرك الذي يرسم الواجهة، والموجود مع كل نسخة Windows — ويقودها عبر بروتوكول **DevTools** بعميل WebSocket مكتوب داخل المشروع (بلا Node ولا Playwright).
- **نافذة حقيقية لكن غير مرئية:** تُنشأ مخفية، ثم تُنقل إلى `-30000,-30000` وتُعلَّم كـ«نافذة أدوات»، فلا تظهر على سطح المكتب ولا في شريط المهام ولا في Alt+Tab. تبقى مع ذلك نافذة كاملة ببصمة GPU، وهذا ما يطلبه فحص الموقع.
- **جلستك المسجّلة:** كوكيز حسابك التي ألصقتها في البرنامج تُحقن في المحرك قبل كل تنقّل، فيقرأ نفس الجلسة التي يقرأها العميل.
- **نافذة واحدة دافئة:** تكلفة الفصل تنقّل واحد (غالبًا أقل من ثانيتين) بدل تشغيل محرك كامل لكل فصل.
- **حل تلقائي:** ينتظر البرنامج تركيب أداة Turnstile ثم ينقرها آليًا عبر مسار إدخال المحرك، وإن لزم فتح صفحة التحدي المستقلة وحلّها وعاد إلى الفصل. الكوكي الناتج `cf_clearance` يبقى في ملف التعريف فلا يتكرر الفحص.
- **جميع الطلبات، لا الفصول فقط:** صفحة الرواية والفهرس ونقاط JSON تنتقل إلى المحرك تلقائيًا إذا فشل الاتصال المباشر أو صادف تحديًا.
- **ملف تعريف مستقل:** `%LOCALAPPDATA%\NovelHunter\embedded-session` — منفصل عن نافذة تسجيل الدخول.
- **يعمل في سطر الأوامر أيضًا:** نافذة WebView2 غير المرئية على الخيط الرئيسي والتنزيل على خيط مجاور.

يمكن تعطيل هذا السلوك من خيار **«حل فحص Cloudflare تلقائيًا داخل محرك WebView2 المدمج»** أو بـ`--no-browser`، والعودة عندها إلى الكوكيز و`--turnstile-token` اليدويين.

> **ملاحظة:** عند العمل عبر المحرك لا يُعاد حقن `cf_clearance` القديم عمدًا؛ المحرك يحلّ الفحص بنفسه ويكسب كوكيًا جديدًا صالحًا لملفه التعريفي.

---

## المحللات المدعومة

| المعرّف | المواقع |
| :-- | :-- |
| `freewebnovel` | FreeWebNovel ومراياها (يقرأ العدد الكامل عبر AJAX) |
| `madara` | مواقع ثيم Madara / WP-Manga (مئات المواقع) |
| `novelfull` | NovelFull، NovelBin، NovelPing، NovelNext وعشرات المرايا |
| `novelfire` | NovelFire، NovelPhoenix (فهرس مقسّم، والمتن من `#content`) |
| `readwn` | عائلة Readwn/WuxiaWorld (readwn، wuxiap، fanmtl…) |
| `noblemtl` | مواقع ثيم Noblemtl (noblemtl، daotranslate، jobnib…) |
| `lightnovelworld` | LightNovelWorld، LightNovelPub، NovelPub، WebNovelPub |
| `royalroad` | Royal Road |
| `scribblehub` | Scribble Hub |
| `ao3` | Archive of Our Own (أعمال ومتسلسلات) |
| `fanfiction` | FanFiction.net وFictionPress |
| `wordpress` | مدوّنات WordPress وBlogspot الشائعة |
| `wtrlab` | WTR-Lab (قائمة الفصول والمتن من JSON الموقع) |
| `generic` | أي موقع آخر عبر اكتشاف الفهرس واستخراج المتن تلقائيًا |

المحرّك العام يبحث عن رابط الفهرس، يجمع الروابط الشبيهة بالفصول، ويستخرج المتن بخوارزمية كثافة النص (نفس فكرة `HeuristicScanner` في الإضافة الأصلية).

<details>
<summary><strong>WTR-Lab — التفاصيل الكاملة (JSON، التذاكر، التشفير)</strong></summary>

<br/>

الموقع لا يضع الفصول في HTML بل في واجهات JSON:

- **قائمة الفصول:** `GET https://wtr-lab.com/api/chapters/<id>` — يجلب كل الفصول (مئات) وليس المعروض فقط، ويحافظ على ترتيب الموقع نفسه.
- **متن الفصل:** `POST https://wtr-lab.com/api/reader/get` مع `raw_id` و`chapter_id` و`chapter_no`، ثم قراءة `content_url` أو المتن المضمّن.
- **التشفير:** بعض الردود تُعاد بصيغة `arr:` أو `str:` (AES-256-GCM) ويفكّها البرنامج تلقائيًا.
- **الفصول المقفلة:**
  - غير مسجّل → `{"success": false, "error": "You are not logged in!", "code": 1401}`. الحل: تسجيل الدخول.
  - مسجّل وفصل مقفل → `{"success": false, "code": "CHAPTER_LOCKED", "cost": N}`. هذه ليست مشكلة كوكيز ولا Turnstile، بل نظام تذاكر الموقع. الحل: `--unlock all` (أو 10/25/50/100) من رصيدك، بعد طباعة التكلفة والرصيد قبل أي خصم.
- **تحدي Turnstile:** عند الاشتباه في نشاط غير معتاد → `{"requireTurnstile": true}`، ويعرض البرنامج الفصل في محرك WebView2 المدمج ويحلّه تلقائيًا (انظر الأعلى).

**كوكيز WTR-Lab — الطريقة الأسهل:** «الخيارات المتقدمة» ← **«فتح نافذة تسجيل الدخول»**، سجّل الدخول وأكمل أي تحدي، فيلتقط البرنامج كوكيز الجلسة (بما فيها HttpOnly و`cf_clearance`) تلقائيًا. زر **«التقاط الكوكيز الآن»** يلتقطها يدويًا.

**يدويًا:** سجّل الدخول في متصفحك، افتح أي فصل لإكمال التحدي، صدّر كوكيز `wtr-lab.com` بإضافة مثل **Get cookies.txt LOCALLY** أو **Cookie-Editor**، ثم مرّرها بـ`--cookies` أو `--cookies-text` أو ألصقها في الواجهة. استخدم **نفس User-Agent** للمتصفح، لأن `cf_clearance` مرتبط به.

```bash
# اختبار سريع: فصل واحد
NovelHunter-cli.exe --cookies cookies.json --chapters 1 -o test.txt "https://wtr-lab.com/en/novel/<id>/<slug>"

# فتح الفصول المقفلة من رصيدك ثم تنزيل الكتاب
NovelHunter-cli.exe --cookies cookies.json --unlock all -o book.epub "https://wtr-lab.com/en/novel/<id>/<slug>"
```

يُرسَل سطر الكوكيز إلى مضيف الرواية فقط (لا إلى خوادم الصور)، وتُحترم نطاقات الكوكيز و`Secure` و`Path`.

</details>

<details>
<summary><strong>المواقع المحمية بكوكيز (Royal Road، Scribble Hub، وغيرها)</strong></summary>

<br/>

بعض المواقع ترفض العملاء غير المتصفحين وتعيد `403`. الحل تمرير كوكيز جلستك:

1. ثبّت **Get cookies.txt LOCALLY** أو **Cookie-Editor** في متصفحك.
2. سجّل الدخول وصدّر الكوكيز (Netscape أو JSON).
3. في الواجهة: **خيارات متقدمة ← ملف كوكيز المتصفح**.
4. إن استمر الرفض، الصق **User-Agent** متصفحك في الحقل المخصص.

> البرنامج لا يكسر الحماية؛ يستخدم جلستك المشروعة تمامًا كما يفعل متصفحك.

</details>

---

## سطر الأوامر

```bash
# عرض الفصول فقط دون تنزيل
NovelHunter-cli.exe --list "https://example.com/novel/my-book"

# تحويل كامل مع اختيار فصول
NovelHunter-cli.exe "https://example.com/novel/my-book" -o "My Book.epub" --chapters 1-40,45

# آخر 20 فصلًا فقط
NovelHunter-cli.exe "https://example.com/novel/my-book" --latest 20

# استعراض المحللات المتاحة
NovelHunter-cli.exe --list-parsers
```

| الخيار | الوصف |
| :-- | :-- |
| `-o, --output <FILE>` | مسار ملف EPUB الناتج |
| `--toc <URL>` | رابط الفهرس إذا اختلف عن رابط الرواية |
| `--chapters <RANGE>` | مثل `1-20,25` |
| `--start` / `--end` / `--latest` / `--max` | تحديد النطاق |
| `--delay <MS>` | التأخير بين الطلبات |
| `--no-images` | تجاهل الصور |
| `--remove-author-notes` | حذف ملاحظات المؤلف |
| `--cover <URL>` | صورة غلاف مخصصة |
| `--parser <ID>` | فرض محلّل معيّن |
| `--cookies <FILE>` | ملف كوكيز Netscape أو JSON |
| `--cookies-text <TEXT>` | كوكيز ملصوقة كنص |
| `--cookie "<HEADER>"` | ترويسة `Cookie:` خام |
| `--user-agent "<UA>"` | User-Agent مخصص |
| `--turnstile-token <T>` | رمز Turnstile لمرة واحدة |
| `--no-browser` | تعطيل العرض عبر محرك WebView2 المدمج |
| `--unlock <COUNT\|all>` | WTR-Lab: فتح الفصول المقفلة من رصيد التذاكر |
| `--cache <DIR>` | حفظ الفصول لاستئناف التنزيل |
| `--txt` | الحفظ بصيغة `.txt` |
| `--list` / `--list-parsers` | عرض الفصول / المحللات فقط |

### الفصول التي تفشل

الكتاب لا يحتوي أي فقرة بديلة من نوع «تعذّر تنزيل هذا الفصل». الفصل الفاشل يُستبعد، ويُسجَّل في:

- **سجل العمليات:** سطر `Chapter N failed: …` وقائمة بالفصول الناقصة في النهاية.
- **تقرير بجانب الكتاب:** `اسم الكتاب.failed.txt` برقم كل فصل وعنوانه ورابطه وسبب فشله.
- **الواجهة:** تنبيه أصفر بعد البناء بعدد الفصول الناقصة وقائمتها وزر **«فتح التقرير»**.

هكذا يبقى داخل الكتاب نص حقيقي فقط، ويمكنك إعادة تنزيل الناقص بـ`--chapters` أو بالاستئناف.

---

## بنية المشروع

```mermaid
flowchart LR
    A([رابط الرواية]) --> B{كشف الموقع}
    B --> C[المحلّل المناسب]
    C --> D[جلب الفهرس]
    D --> E[تنزيل الفصول]
    E --> F{المحتوى؟}
    F -->|JSON API| G[فك التشفير وتنظيف المتن]
    F -->|تحدي Cloudflare| H[محرك WebView2 المدمج]
    H --> E
    G --> I[بناء EPUB 3 / TXT]
    I --> J([كتاب جاهز])
```

```
NovelHunter/
├── src/
│   ├── dom.rs            محرّك DOM + محرّك CSS selectors + مُسلسِل XHTML
│   ├── http.rs           عميل HTTP مع كوكيز وإعادة محاولة وترميز
│   ├── extract.rs        اكتشاف متن الفصل وتنظيفه (HeuristicScanner)
│   ├── chapter_title.rs  التعرف الذكي على رقم الفصل داخل العنوان
│   ├── adapters.rs       محرّكات المواقع + الاكتشاف التلقائي
│   ├── images.rs         تنزيل الصور وتضمينها
│   ├── meta.rs           بيانات الكتاب (العنوان، المؤلف، الوسوم…)
│   ├── epub.rs           مولّد EPUB 3 (OPF/NCX/Nav/XHTML/ZIP)
│   ├── pipeline.rs       خط الأنابيب المشترك بين الواجهة والطرفية
│   ├── browser.rs        عميل DevTools (WebSocket) + حقن الكوكيز
│   ├── embedded.rs       نافذة WebView2 غير المرئية
│   ├── host.rs           مضيف Tauri لسطر الأوامر
│   └── bin/gui.rs        تطبيق Tauri + أوامر IPC
├── ui/                   واجهة HTML/CSS/JS داكنة (RTL)
├── icons/                أيقونات التطبيق
├── screenshots/          صور الواجهة
├── tests/                اختبارات وfixtures
└── tauri.conf.json       إعداد النافذة
```

### لماذا Rust؟

لأن التحويل الحقيقي ليس «جلب صفحة»: محرّك CSS، تسلسل XHTML صحيح، ZIP، صور، تشفير AES، وWebSocket كلها تعمل في عملية واحدة بلا runtime خارجي. النتيجة ملف تنفيذي واحد يبدأ فورًا، يستهلك ذاكرة قليلة، ولا يطلب منك تثبيت Python أو Node.

---

## البناء من المصدر

المتطلبات: **Rust 1.90+** (تم البناء بـ 1.100.1) على Windows، ومحرك WebView2.

```bash
git clone https://github.com/PearioTv/NovelHunter.git
cd NovelHunter
cargo build --release --bin webtoepub --bin webtoepub-gui
```

- الواجهة: `target/release/webtoepub-gui.exe` (تُنشر باسم `NovelHunter.exe`)
- الطرفية: `target/release/webtoepub.exe` (تُنشر باسم `NovelHunter-cli.exe`)

> إن لم يكن Visual Studio/MSVC مثبتًا، يكفي toolchain GNU مع [w64devkit](https://github.com/skeeto/w64devkit):
> `rustup toolchain install stable-x86_64-pc-windows-gnu`. في هذه الحالة انسخ `WebView2Loader.dll` (من حزمة `webview2-com-sys` داخل `%USERPROFILE%\.cargo\registry`) إلى جوار `NovelHunter.exe` — وهي مضمّنة في حزمة `release`.

### الاختبارات

```bash
cargo test
```

- **60 اختبار وحدة**: محرّك CSS، تسلسل XHTML، EPUB، TXT، الكوكيز، الترميز، ترقيم الصفحات، التعرف الذكي على رقم الفصل، ترتيب الفصول، محلّلات WTR-Lab وNovelFire/NovelPhoenix وNovelPing، دفعات فتح الفصول، تخطي المقفلة، وتحويل صفحة الفصل إلى HTML.
- اختبار تكاملي على فهرس بأرقام مزدوجة للتأكد أن كل مدخل يبقى فصلًا واحدًا.
- اختبارات واجهة آلية عبر WebView2 المدمج.
- **EPUBCheck 5.2.1:** `0 أخطاء / 0 تحذيرات`.

---

## استكشاف الأخطاء

| المشكلة | السبب والحل |
| :-- | :-- |
| `Security Check Required` | فحص Cloudflare — اترك خيار المحرك المدمج مفعّلًا، أو مرّر كوكيز جديدة. |
| `You are not logged in` | سجّل الدخول وصدّر الكوكيز، أو استخدم نافذة تسجيل الدخول داخل البرنامج. |
| `CHAPTER_LOCKED` | الفصل مدفوع بتذاكر الموقع، وليس عطلًا — استخدم `--unlock`. |
| فشل كل الفصول | لا يُكتب ملف فارغ؛ يظهر السبب في السجل والتقرير. |
| النص يظهر `arr:` أو `str:` | البرنامج يفكّه تلقائيًا؛ إن استمر فالمشكلة في الكوكيز/التحدي لا في التشفير. |
| الموقع يرفض بـ`403` | مرّر كوكيز الجلسة وUser-Agent من المتصفح نفسه. |
| البطء أو الحجب | ارفع `--delay` ونزّل على دفعات (1-200 ثم 201-400). |

### حدود معروفة

- تحدي Cloudflare الذي يطلب **أحجية صور** هو الحالة الوحيدة غير القابلة للحل برمجيًا؛ يعيد البرنامج المحاولة بملف تعريف نظيف في التشغيل التالي.
- بعض المواقع تغيّر بنيتها؛ استخدم `--toc` أو `--parser` يدويًا.
- الكتب المحمية بـ DRM أو خلف دفع لا تُدعم.

---

## المساهمة

المشروع مفتوح المصدر ويرحّب بالمساهمات:

- أبلغ عن خطأ أو اقترح ميزة عبر [Issues](https://github.com/PearioTv/NovelHunter/issues).
- أرسل تحسيناتك عبر Pull Request مع وصف واضح.
- شغّل `cargo test` قبل إرسال أي تعديل على كود Rust.

---

## الترخيص وإخلاء المسؤولية

هذا المشروع مكتوب من الصفر بلغة Rust ومرخّص بموجب **رخصة MIT**. وهو غير مرتبط رسميًا بمشروع WebToEpub الأصلي.

يرجى احترام شروط استخدام المواقع وحقوق المؤلفين. الأداة للاستخدام الشخصي في تنزيل ما تملك حق قراءته، ولا تشجّع على انتهاك حقوق النشر.

<div align="center">

**صُنع بعناية بـ Rust**

[تيليجرام](https://t.me/Dowge) · [Issues](https://github.com/PearioTv/NovelHunter/issues) · [Releases](https://github.com/PearioTv/NovelHunter/releases)

</div>
