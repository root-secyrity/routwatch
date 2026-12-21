# Diagrams

Five maps of routwatch 0.14.0, each in English and Arabic. Every map comes as a
self-contained HTML file and as a still PNG preview of the same drawing.

The maps were drawn with Archify 3.2 from the source tree at commit
`36d036eb383a84c3f29cd31aa81feb09db4bd8cc` plus the 0.14.0 release-engineering changes.
Every component cites the source lines it was taken from, and each citation was checked to
land on the named symbol at that commit. Nothing here is hand-drawn, and nothing here
describes a device that was tested: the maps describe the code.

## The maps

| Map | What it shows | English | Arabic |
|---|---|---|---|
| System architecture | routwatch as one binary: the CLI and TUI loop exchange messages with one router worker thread, which reads the CPE in tiers through the shared collect path; writes take a separate path that runs only after both write gates and is decided by reading the router back; the Network engine probes from this host, never through the router | [HTML](routwatch-system.en.html) · [PNG](routwatch-system.en.png) | [HTML](routwatch-system.html) · [PNG](routwatch-system.png) |
| Router communication | a sequence in five stages: login (CSRF token, `password_type`, the `SesTokInfo` fallback), the first full read, tiered polling with its backoff when the session is lost, one guarded band write verified by re-reading `net/net-mode` until the mask matches or `verify_secs` runs out, and the logout on quit | [HTML](routwatch-router-communication.en.html) · [PNG](routwatch-router-communication.en.png) | [HTML](routwatch-router-communication.html) · [PNG](routwatch-router-communication.png) |
| Network measurement engine | Network keys drive `NetworkView`, which starts `MeasureEngine` runs on bounded probe slots; each attempt is a system `ping` or a TCP connect from this host; samples land in a bounded `MeasureStore` beside the speed-test phases; radio samples carry the router's read time, and `correlation_events` lines the two streams up by timestamp only; `HostFacts` builds the topology model from `/proc/net` and `/sys/class/net` | [HTML](routwatch-network-engine.en.html) · [PNG](routwatch-network-engine.en.png) | [HTML](routwatch-network-engine.html) · [PNG](routwatch-network-engine.png) |
| Rendering architecture | one frame: the loop draws only when a frame is due and calls `ui::draw` with a read-only `&App`; each tab goes to the router panels or the Network pages, drawn with the Unicode style by default or the ASCII graph style; Kitty RGBA images are opt-in and used only in a local Kitty window; `routwatch preview` renders the same `ui::draw` into a test backend | [HTML](routwatch-rendering.en.html) · [PNG](routwatch-rendering.en.png) | [HTML](routwatch-rendering.html) · [PNG](routwatch-rendering.png) |
| Recording and replay | the two writers of a `.rwr` file (JSONL, one frame per line, mode 0600): `routwatch record` and the `*` key on the Network tab, which always redacts and adds the probe samples measured after the key press; `record::load` skips damaged lines and folds appendix-only lines back into their frame; `routwatch replay` prints JSON or plays the frames into the same panels with no router contact and no probe | [HTML](routwatch-recording-replay.en.html) · [PNG](routwatch-recording-replay.en.png) | [HTML](routwatch-recording-replay.html) · [PNG](routwatch-recording-replay.png) |

A written tour of the same modules is in [`../architecture.md`](../architecture.md).

## How to open them

The HTML files open locally: download the file and open it in any browser. There is no
server, no install and no account. CSS, JavaScript and themes are embedded in each file,
so it works offline.

The PNG files are dark-mode stills, 1600 pixels wide, for places that cannot run HTML.

## Notes on regeneration

- Archify embeds an em dash (U+2014) in its own interface strings. After every
  regeneration the pages are normalized to a hyphen, because the project check rejects
  that character in docs.
- Archify sets `lang="ar"` on the Arabic pages but no text direction. A small style block
  (`rw-rtl`) is added to each Arabic page after generation so notes, cards and the node
  index read right to left; it has to be added again after a new run.
- The edits after generation change the files, so `archify check` reports their
  provenance as unknown. That is expected.

---

<div dir="rtl">

# المخططات

خمس خرائط لـ routwatch 0.14.0، بالإنجليزية والعربية. كل خريطة ملف HTML قائم بذاته، مع صورة
PNG ثابتة للرسم نفسه.

رُسمت الخرائط بـ Archify 3.2 من شجرة المصدر عند الالتزام
`36d036eb383a84c3f29cd31aa81feb09db4bd8cc` مع تغييرات هندسة الإصدار 0.14.0. كل مكوّن يذكر
أسطر الشيفرة التي أُخذ منها، وتُحقِّق من أن كل إحالة تقع على الرمز المسمّى عند ذلك الالتزام.
لا شيء هنا مرسوم يدويًا، ولا شيء يصف جهازًا جرى اختباره: الخرائط تصف الشيفرة.

| الخريطة | ما تعرضه | العربية | English |
|---|---|---|---|
| البنية العامة للنظام | ملف تنفيذي واحد: حلقة CLI وTUI تتبادل الرسائل مع خيط عامل واحد للراوتر يقرأ الجهاز على طبقات عبر مسار الجمع المشترك؛ وللكتابة مسار مستقل لا يعمل إلا بعد بوابتي الكتابة ويُحكم فيه بقراءة الراوتر من جديد؛ ومحرك Network يقيس من هذا المضيف لا عبر الراوتر | [HTML](routwatch-system.html) · [PNG](routwatch-system.png) | [HTML](routwatch-system.en.html) · [PNG](routwatch-system.en.png) |
| الاتصال بالراوتر | تسلسل من خمس مراحل: الدخول، وأول قراءة كاملة، والاستطلاع بالطبقات مع الانتظار المتزايد عند فقد الجلسة، وكتابة نطاقات محروسة تُتحقَّق بإعادة قراءة `net/net-mode`، والخروج عند الإنهاء | [HTML](routwatch-router-communication.html) · [PNG](routwatch-router-communication.png) | [HTML](routwatch-router-communication.en.html) · [PNG](routwatch-router-communication.en.png) |
| محرك قياس الشبكة | مفاتيح Network تحرّك `NetworkView` فتبدأ تشغيلات `MeasureEngine` على خانات مجسات محدودة؛ كل محاولة `ping` من النظام أو اتصال TCP من هذا المضيف؛ والعينات في `MeasureStore` محدود؛ ويربط `correlation_events` تيار الراديو بتيار القياس بالتوقيت وحده | [HTML](routwatch-network-engine.html) · [PNG](routwatch-network-engine.png) | [HTML](routwatch-network-engine.en.html) · [PNG](routwatch-network-engine.en.png) |
| بنية الرسم | إطار واحد: لا ترسم الحلقة إلا عند استحقاق إطار، و`ui::draw` يقرأ `&App` فقط؛ Unicode افتراضيًا أو نمط ASCII، وصور Kitty RGBA اختيارية في نافذة Kitty محلية فقط | [HTML](routwatch-rendering.html) · [PNG](routwatch-rendering.png) | [HTML](routwatch-rendering.en.html) · [PNG](routwatch-rendering.en.png) |
| التسجيل والإعادة | الكاتبان لملف `.rwr`: الأمر `routwatch record` والمفتاح `*` في Network الذي يحجب دائمًا؛ و`record::load` يتجاوز الأسطر التالفة؛ و`routwatch replay` يعرض الإطارات بلا اتصال بالراوتر ولا قياس | [HTML](routwatch-recording-replay.html) · [PNG](routwatch-recording-replay.png) | [HTML](routwatch-recording-replay.en.html) · [PNG](routwatch-recording-replay.en.png) |

تُفتح ملفات HTML محليًا في أي متصفح بلا خادم ولا اتصال. صور PNG لقطات داكنة بعرض 1600 بكسل.

</div>
