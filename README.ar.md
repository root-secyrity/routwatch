<div dir="rtl">

<h1 align="center">routwatch</h1>

<p align="center"><strong>مدير لأجهزة Huawei LTE/5G CPE داخل الطرفية.</strong><br>
الإشارة والنطاقات وحركة البيانات والعملاء والرسائل وDNS وحالة الجهاز من واجهة الراوتر نفسها،<br>
مع قياسات زمن الاستجابة والسرعة والمسار من الحاسوب الذي تشغّله عليه.</p>

<p align="center">
  <a href="https://github.com/root-secyrity/routwatch/actions/workflows/ci.yml"><img src="https://github.com/root-secyrity/routwatch/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/root-secyrity/routwatch/releases/latest"><img src="https://img.shields.io/github/v/release/root-secyrity/routwatch" alt="آخر إصدار"></a>
  <a href="https://crates.io/crates/routwatch"><img src="https://img.shields.io/crates/v/routwatch" alt="crates.io"></a>
  <img src="https://img.shields.io/badge/MSRV-1.88-orange" alt="MSRV 1.88">
  <img src="https://img.shields.io/badge/platform-Linux-blue" alt="المنصة: Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="الترخيص: MIT"></a>
</p>

<p align="center"><a href="README.md">English</a> · <strong>العربية</strong></p>

<p align="center">
  <img src="docs/screenshots/demo.gif" alt="routwatch: اللوحة الرئيسية، زمن الاستجابة في Network، الطوبولوجيا، الترابط، اختبار سرعة حي برسمين منفصلين للتنزيل والرفع، ثم Signal وAlign وBands" width="100%">
</p>

<details>
<summary><strong>المحتويات</strong></summary>

- [لماذا routwatch](#لماذا-routwatch)
- [التبويبات العشرة](#التبويبات-العشرة)
- [لقطات الشاشة](#لقطات-الشاشة)
- [تطور الشبكة (Network Evolution)](#تطور-الشبكة-network-evolution)
- [ذكاء الراديو (Radio Intelligence)](#ذكاء-الراديو-radio-intelligence)
- [التثبيت](#التثبيت)
- [البدء السريع](#البدء-السريع)
- [من دون الواجهة التفاعلية](#من-دون-الواجهة-التفاعلية)
- [المفاتيح](#المفاتيح)
- [الرسم: Unicode وKitty وASCII](#الرسم-unicode-وkitty-وascii)
- [الخصوصية وأمان الكتابة](#الخصوصية-وأمان-الكتابة)
- [التوافق والحدود المعروفة](#التوافق-والحدود-المعروفة)
- [الخرائط المعمارية](#الخرائط-المعمارية)
- [التوثيق](#التوثيق)
- [خارطة الطريق](#خارطة-الطريق)
- [المساهمة والشكر والترخيص](#المساهمة-والشكر-والترخيص)

</details>

## لماذا routwatch

- **شاشة واحدة للجهاز كله.** الراديو والناقل والنطاق، والإنتاجية، والعملاء، والرسائل،
  وDNS، وصحة الجهاز، تُقرأ من واجهة HTTP الخاصة بالراوتر وتُحدَّث على طبقات زمنية.
- **قياسات من جهتك أنت من الرابط.** زمن استجابة ICMP وTCP، واختبارات سرعة مع زمن
  الاستجابة لكل مرحلة، ومسارات المضيف ومسار منطقي، كلها تؤخذ من هذا الحاسوب وتُصفّ زمنيًا
  بجوار قراءات الراديو من الراوتر.
- **أرقام صادقة.** القيمة التي لم يرسلها الراوتر، أو المهلة المنتهية، أو العينة غير المسجلة
  تبقى مفقودة وتُرسم فجوةً أو تُذكر بالكلمات، ولا تُرسم صفرًا أبدًا.
- **كتابة محروسة.** القراءة مجانية. وكل كتابة (النطاقات، DNS، Wi-Fi، الرسائل، إعادة التشغيل)
  تحتاج `--allow-write`، وتطلب تأكيدًا، وتُتحقَّق بقراءة الراوتر مرة أخرى.
- **خفيف وقابل للنقل.** ملف تنفيذي واحد ثابت، بلا خدمة خلفية ولا حساب ولا قياس عن بعد.
  Unicode افتراضيًا، ورسوم Kitty عند طلبها، ونمط رسم ASCII عند الحاجة.

ينتمي إلى عائلة `syswatch` / `netwatch` / `diskwatch`: الشكل نفسه لملف الإعداد،
والسمات نفسها، والمفاتيح نفسها.

## التبويبات العشرة

| المفتاح | التبويب | ما يعرضه |
|---|---|---|
| `1` | Dashboard | سطر العنوان، وصفوف المقاييس مع الأدنى وp50 وp95 والأعلى على عدد عيناتها، والأجهزة، والأحداث، والعدادات، والإنتاجية، وخريطة الإشارة مع تاريخها |
| `2` | Bands | الناقل المخدِّم، ومصفوفة النطاقات، وتاريخ النطاقات المرصود، والإعداد الحالي والمقترح، وأمان الكتابة |
| `3` | Traffic | شهر الراوتر وإجماليه والجلسة والسجل المحلي كأرقام مسماة، والميزانية ومصدرها، والاستهلاك اليومي، والفجوات، وتغطية الدورة |
| `4` | Network | ست صفحات تُقاس من هذا المضيف: Overview وLatency وSpeed & Quality وTopology وCorrelation وDiagnostics |
| `5` | Clients | أجهزة Wi-Fi والكابل في قائمة واحدة مع لوحة فحص، وبحث، ومرشحات، والحضور في كل قراءة، والمضيفون المعروفون غير المتصلين |
| `6` | SMS | صندوق الوارد، والمرسلون، والتخزين، وقارئ يكبر مع النافذة |
| `7` | Device | الهوية، والاتصال، وقدرة كل نقطة نهاية، وحداثة كل قراءة، وأزمنة القراءة في هذه الجلسة |
| `8` | DNS | هل التأخير من DNS أم من الشبكة، بقياس يبدأ بمفتاح `m` فقط: الحكم، وخوادم هذا الجهاز، وأين يذهب الوقت، ورسم لكل مجموعة، ثم إعداد DNS في الراوتر مع الإعدادات الجاهزة وصف الكتابة المحروس |
| `9` | Signal | أربع بطاقات قراءة فوق تاريخ واحد متزامن، وسياق الراديو، وسلامة البيانات، وأحداث الراديو |
| `0` | Align | حكم توجيه الهوائي بجوار دليله، وتاريخ SINR، والاستقرار، والخلية المخدِّمة، والخلايا المرصودة |

ترتّب اللوحات نفسها حسب ما تحمله وحجم الطرفية: النافذة الأكبر تعرض صفوفًا أكثر وتاريخًا
أطول بدل صناديق أعرض فارغة.

## لقطات الشاشة

كل لقطة أدناه هي التطبيق الحقيقي كما ترسمه Kitty بحجم 160 عمودًا و45 صفًا، يعمل أمام
راوتر اصطناعي داخل مختبر شبكة معزول. لا يظهر في أي منها راوتر أو جهاز أو عنوان حقيقي.
طريقة إنتاجها: [`docs/screenshots/README.md`](docs/screenshots/README.md).

| Dashboard | Network: Latency |
|---|---|
| ![اللوحة الرئيسية](docs/screenshots/standard/01-dashboard.png) | ![صفحة زمن الاستجابة](docs/screenshots/standard/04-network-latency.png) |
| **Network: Speed & Quality** | **Network: Topology MAP** |
| ![رسمان منفصلان للتنزيل والرفع مع زمن الاستجابة لكل مرحلة](docs/screenshots/standard/04-network-speed-quality.png) | ![خريطة الطوبولوجيا المنطقية مع وسم الدليل لكل وصلة](docs/screenshots/standard/04-network-topology-map.png) |
| **Network: Correlation** | **Signal** |
| ![تغيير خلية محدد مع مسارات RTT وSINR والتذبذب وRSRP خلال الستين ثانية حوله بمؤشر واحد](docs/screenshots/standard/04-network-correlation.png) | ![أربع بطاقات قراءة فوق تاريخ واحد متزامن](docs/screenshots/standard/09-signal.png) |
| **Align** | **Traffic** |
| ![الحكم ودليله وتاريخ SINR والخلايا المرصودة](docs/screenshots/standard/10-align.png) | ![شهر الراوتر والسجل والميزانية والاستهلاك اليومي](docs/screenshots/standard/03-traffic.png) |

<details>
<summary><strong>لقطات أكثر</strong>: كل تبويب وكل صفحة Network، والتخطيط المفصّل 200x55، ورسم Kitty وASCII، والطبقات المنبثقة، وطرفية صغيرة</summary>

| Bands | Clients |
|---|---|
| ![Bands](docs/screenshots/standard/02-bands.png) | ![Clients](docs/screenshots/standard/05-clients.png) |
| **SMS** | **Device** |
| ![SMS مع رسالة مفتوحة](docs/screenshots/standard/06-sms.png) | ![Device](docs/screenshots/standard/07-device.png) |
| **DNS** | **Network: Overview** |
| ![DNS](docs/screenshots/standard/08-dns.png) | ![Network Overview](docs/screenshots/standard/04-network-overview.png) |
| **Network: Latency مع عينة مثبتة** | **Network: Diagnostics** |
| ![زمن الاستجابة مع مؤشر مثبت على عينة](docs/screenshots/standard/04-network-latency-pinned.png) | ![Diagnostics](docs/screenshots/standard/04-network-diagnostics.png) |
| **Network: Topology HOST** | **Network: Topology PATH** |
| ![Topology HOST](docs/screenshots/standard/04-network-topology-host.png) | ![Topology PATH](docs/screenshots/standard/04-network-topology-path.png) |
| **رسم Kitty RGBA** (`kitty_latency = true`) | **نمط ASCII** (`--graph ascii`) |
| ![زمن الاستجابة بصورة Kitty RGBA](docs/screenshots/renderers/kitty-latency.png) | ![زمن الاستجابة بنمط ASCII](docs/screenshots/renderers/ascii-latency.png) |
| **التخطيط المفصّل 200x55** | **طرفية صغيرة 100x30** |
| ![Dashboard بحجم 200x55](docs/screenshots/detailed/01-dashboard.png) | ![Dashboard بحجم 100x30](docs/screenshots/compact/dashboard.png) |
| **شاشة المساعدة** (`?`) | **مراجعة الكتابة والكتابة معطلة** |
| ![شاشة المساعدة](docs/screenshots/states/help.png) | ![مراجعة كتابة Bands بلا --allow-write](docs/screenshots/states/bands-write-review.png) |

الفهرس الكامل، مع كل ملف والحجم الذي التُقط به، في
[`docs/screenshots/README.md`](docs/screenshots/README.md).

</details>

## تطور الشبكة (Network Evolution)

يقيس تبويب Network **مسار هذا المضيف نفسه عبر الـ CPE**. تعمل المجسات في محركها الخاص
بمعزل عن استطلاع الراوتر: لا تفتح جلسة على الراوتر، ولا تبدأ إلا حين تضغط `Enter`،
ويلغيها `x`.

| الصفحة | ما تجيب عنه |
|---|---|
| Overview | RTT والتذبذب والفقد وآخر تنزيل ورفع مع مصدرهما، واتجاهات خمس عشرة دقيقة، وحالة الراديو والراوتر، وآخر الأحداث |
| Latency | كل هدف على مقياسه الخاص ضمن نافذة زمنية واحدة، والردود المفقودة علامات تحت الخط، والإحصاءات (P50 وP95 وP99 والتذبذب والفقد)، ولوحة فحص لعينة مثبتة، وتوزيع الردود |
| Speed & Quality | اختبار سرعة حي برسمين منفصلين **للتنزيل** و**الرفع**، لكل منهما مقياسه، وزمن الاستجابة لكل مرحلة (خمول، تنزيل، رفع، تعافٍ)، والاختبارات المحفوظة |
| Topology | **MAP**: المضيف والواجهات والبوابات والراوتر والوصول والمشغل مع وسوم الدليل؛ **HOST**: الواجهات والمسارات والجيران والمعدلات من `/proc` و`/sys`؛ **PATH**: المسار المنطقي إلى الهدف و`tracepath` اختياري |
| Correlation | الأحداث أولًا، ثم RTT وSINR والإنتاجية والتذبذب وRSRP وRSRQ حول الحدث المختار بمؤشر واحد، مع الستين ثانية قبله وبعده |
| Diagnostics | الأهداف، وخانات المجسات، والواجهات، وحالة واجهة الراوتر، والمحاولات حسب النتيجة، والمئينات، وسجل النشاط |

- **الأنماط**: يدوي (60 محاولة)، ودوري (محاولة كل 300 ثانية)، ومستمر (محاولة كل ثانية حتى
  `x`)؛ تتوقف المراقبة أثناء اختبار السرعة ولا يُحتسب التوقف فقدًا.
- **دليل لا تخمين**: كل وصلة في الطوبولوجيا تقول إن كانت مرصودة، أو أبلغ عنها الراوتر، أو
  مقيسة، أو مستنتجة، أو غير متحقق منها، وCorrelation تعرض ما حدث في الوقت نفسه، لا ما سبّبه.
- **التسجيل**: يسجّل `*` تبويب Network في ملف `.rwr` محجوب الهوية، يعيد `routwatch replay`
  تشغيله دون أي قياس.

التفاصيل: [`docs/network.md`](docs/network.md) · المفاتيح: [`docs/keys.md`](docs/keys.md#network-tab-4).

## ذكاء الراديو (Radio Intelligence)

تقرأ Bands وSignal وAlign **تاريخ راديو واحدًا وهوية خلية واحدة**، فتتفق التبويبات الثلاثة
على ما أبلغ عنه الراوتر ومتى.

- تُعرَّف الخلية بالناقل وPCI في كل مكان، وتحمل كل قراءة زمن إطارها.
- إحصاءات لكل نافذة (من 30 ثانية حتى ساعة، متى غطاها التاريخ): الحالي والأدنى والأعلى
  وP10 والوسيط وP90، مع عدّ القراءات مقابل ما يعد به معدل التحديث.
- قائمة أحداث واحدة تسجّل كل تغيير في الخلية أو الناقل أو النطاق، وكل فجوة في القراءة،
  وكل قراءة خارج المدى، وكل اتجاه مؤكد في Align، مرة واحدة.
- يقول Align `NOT COMPARABLE YET` حتى تحمل كل نافذة دليلًا كافيًا، ويفتح `d` طبقة تفاصيل
  راديو للقراءة فقط.

التفاصيل: [`docs/radio.md`](docs/radio.md) · [`docs/bands.md`](docs/bands.md).

## التثبيت

| الطريقة | الأمر |
|---|---|
| حزمة Arch بلا بناء | `curl -LO https://github.com/root-secyrity/routwatch/releases/download/v0.15.0/routwatch-0.15.0-1-x86_64.pkg.tar.zst && sudo pacman -U routwatch-0.15.0-1-x86_64.pkg.tar.zst` |
| ملف musl ثابت | [x86_64](https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-x86_64-linux-musl) أو [aarch64](https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-aarch64-linux-musl): لا يعتمد على مكتبات، ويعمل على Arch وDebian وUbuntu وFedora وAlpine وRaspberry Pi OS |
| حزمة Debian / Ubuntu | `curl -LO https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-amd64.deb && sudo apt install ./routwatch-amd64.deb` (`routwatch-arm64.deb` على arm64) |
| حزمة Fedora | `curl -LO https://github.com/root-secyrity/routwatch/releases/latest/download/routwatch-x86_64.rpm && sudo dnf install ./routwatch-x86_64.rpm` (`routwatch-aarch64.rpm` على arm64) |
| أي توزيعة، من crates.io | `cargo install routwatch --locked` (يحتاج Rust 1.88 أو أحدث) |
| أي توزيعة، من المصدر | `git clone https://github.com/root-secyrity/routwatch.git && cd routwatch && sudo make install` |
| Windows 10/11 عبر WSL2 | ثبّت الملف الثابت داخل WSL ([التفاصيل](docs/platforms.md#windows)) |

حزمة Arch غير موقّعة، فنزّل الملف أولًا ثم سلّمه إلى `pacman`. الشهادات والبصمات والإكمال
التلقائي وملاحظات البناء: [`docs/install.md`](docs/install.md).

## البدء السريع

```sh
routwatch --generate-config            # writes ~/.config/routwatch/config.toml at mode 0600
$EDITOR ~/.config/routwatch/config.toml
routwatch                              # read-only TUI
routwatch --allow-write                # the same TUI with the write keys enabled
```

اضغط `?` لمفاتيح التبويب الذي أمامك و`,` لطبقة الإعدادات. يمكن أن تأتي كلمة المرور من
`--password-stdin` أو `ROUTWATCH_PASSWORD` أو `secret-tool` أو ملف الإعداد. كل مفاتيح ملف
الإعداد: [`docs/configuration.md`](docs/configuration.md).

## من دون الواجهة التفاعلية

```sh
routwatch status --waybar              # a Waybar custom-module payload
routwatch snapshot --json --redact     # one sample as JSON, identities hidden
routwatch doctor --live --json         # reachability, login and endpoint capabilities
routwatch speedtest --allow-data       # a download and upload test from this host
routwatch record --interval 2          # sample the router into a .rwr recording
routwatch replay session.rwr           # play a recording in the TUI, no router needed
routwatch share --redact               # one document for a "support my model" issue
```

تجيب أيضًا `bands` و`dns` و`sms` و`device` و`wifi` و`budget` و`history` و`cells`
و`incidents` و`report` و`capabilities` و`config` و`privacy` على المخرج القياسي، وأغلبها بلا
جلسة على الراوتر. كل أمر وخيار ورمز خروج وقاعدة `--redact`:
[`docs/headless.md`](docs/headless.md). التسجيل والإعادة: [`docs/recording.md`](docs/recording.md).

## المفاتيح

| المفتاح | الإجراء |
|---|---|
| `1`-`9`، `0`، `Tab`، `Shift+Tab` | التنقل بين التبويبات |
| `?` | المساعدة: هذه الصفحة، ومعنى كل رقم، وكل المفاتيح؛ و`/` يبحث فيها |
| `:` | أوامر القسم بقيمها؛ و`Enter` يفتح نافذة اختيار أو قائمة كاملة أو نموذجًا |
| `,` أو `S` | الإعدادات: السمة، العرض، معدل التحديث، الميزانية، هوية التقرير |
| `i` | سجل الأحداث |
| `v` / `t` | تبديل العرض (full، gauges، lite، dense) / سمة الألوان |
| `r`، `[` / `]`، `P` | تحديث الآن، فترة التحديث، إيقاف الاستطلاع مؤقتًا |
| `Left` `Right` | صفحات Network |
| `Enter`، `x`، `u`، `o`، `m`، `w` | Network: بدء مجس، إلغاء، إضافة مضيف، ICMP أو TCP، النمط، النافذة الزمنية |
| `T` | اختبار السرعة (يسأل أولًا) |
| `z` | Topology: MAP وHOST وPATH |
| `d` | تفاصيل الراديو في Bands وSignal وAlign |
| `q` | الخروج |

القائمة الكاملة لكل تبويب: [`docs/keys.md`](docs/keys.md).

## المقاييس على الشاشة

قسم **Metrics** في المساعدة (`?` ثم `→`) يشرح كل رقم وكل حالة تظهر على الشاشة، داخل الطرفية
وبلا اتصال، ولا يرسل طلبًا إلى الراوتر ولا إلى الشبكة.

| المجموعة | العناصر |
|---|---|
| الراديو | SINR وRSRP وRSRQ وRSSI |
| الشبكة | RTT وP50 وP95 وP99 وjitter وloss |
| DNS | الاسم المكرر (repeated name)، والأسماء الجديدة (new names)، والثقة (confidence) |
| الحالات | `-`، وstale، وrefused، وunverified، وtimeout، وnot delivered |

- لكل عنصر: ماذا يقيس، ووحدته، وكيف يُقرأ، ومعنى غيابه، وأين يظهر، مع قيمته الآن. مقاييس الراديو
  تُعرض بتصنيفها وعلى مسطرة، والقيمة الغائبة تظهر `-` مع سببها ولا تُرسم صفرًا.
- الحدود في هذه الشروح تُقرأ من الثوابت التي يحكم بها الكود نفسه، فلا تختلف المساعدة عن الشاشة.
  نطاقات الراديو نطاقات عرض لهذه الأداة وليست قاعدة من 3GPP، وحدود حكم DNS مؤقتة لأنها تقوم على
  قياس واحد لشبكة جوال واحدة.
- في **This page**، يفتح `Enter` على رقم من الصفحة شرحَه في Metrics.
- القيم الحالية للحدود مكتوبة في [`docs/limits.md`](docs/limits.md).

## الرسم: Unicode وKitty وASCII

| أسلوب الرسم | كيف تحصل عليه | أين ينطبق |
|---|---|---|
| Unicode (افتراضي) | لا شيء يُضبط | كل طرفية بخط Unicode: خطوط رسم الصناديق الرفيعة، ورسوم braille والكتل |
| Kitty RGBA | `kitty_latency = true` و`kitty_bars = true` تحت `[app]` | نافذة Kitty محلية فقط (لا SSH ولا tmux ولا screen)؛ وما عداها يعود إلى Unicode |
| نمط ASCII | `--graph ascii` أو `graph_style = "ascii"` | البيانات المرسومة بحروف ASCII؛ تبقى الحدود Unicode |

لا ترسم السمة خلفية أبدًا، فتبقى الطرفية الشفافة شفافة. تأتي تسع سمات (يبدّلها `t`)؛
التفاصيل في [`docs/themes.md`](docs/themes.md) و[`docs/charts.md`](docs/charts.md).

## الخصوصية وأمان الكتابة

- **القراءة فقط افتراضيًا.** تبدأ الواجهة وكل مفاتيح الكتابة معطلة؛ يفعّلها `--allow-write`،
  ويرفض خيط الراوتر أي كتابة من تلقاء نفسه بدونه.
- **تأكيد ثم تحقق.** تعرض الكتابة ما سترسله، وتنتظر `y`، ثم ترسله، ثم تقرأ الراوتر حقلًا
  حقلًا، فيظهر أي تراجع صامت. ويطبع `--dry-run` الحمولة بالضبط ولا يرسل شيئًا.
- **الحجب.** يخفي `--redact` الرقم التسلسلي وIMEI وعناوين MAC وعنوان WAN وأسماء العملاء في
  كل أمر يطبع بيانات الراوتر. التسجيلات التفاعلية محجوبة دائمًا، وتقارير `e` محجوبة ما لم
  تختر `full` في الإعدادات.
- **ملفات خاصة.** يجب أن يكون ملف الإعداد بصلاحية 0600 قبل تشغيل أي أمر على الراوتر؛
  وتُكتب التسجيلات والمشاركات والتقارير بصلاحية 0600.
- **لا يغادر الجهاز شيء** سوى الطلبات إلى راوترك أنت، والمجسات واختبارات السرعة التي تبدؤها.

[`docs/privacy.md`](docs/privacy.md) يشرح تدقيق الخصوصية، و[`docs/contracts.md`](docs/contracts.md)
يسرد كل وعد مع الاختبار الذي يحميه.

## التوافق والحدود المعروفة

| الراوتر | البرنامج الثابت | ما تحقق |
|---|---|---|
| Huawei H122-373 | البرنامج 11.0.2.21 (WebUI 11.0.2.1) | كل التبويبات، ومسار كتابة النطاقات مع القراءة العكسية، ورفض كتابة DNS (هذا البرنامج يخفي إعداد DNS في DHCP)، والأوامر بلا واجهة، وتصدير التقارير |
| أي CPE آخر من Huawei | - | **غير مختبر**: يفحص مسار القراءة كل نقطة نهاية ويسمّي ما يرفضه البرنامج الثابت |

يعمل على Linux (x86_64 وaarch64؛ musl ثابت و`.deb` و`.rpm` وArch) وداخل WSL2. إن شغّلته على
طراز آخر، فإن [تقرير الطراز](https://github.com/root-secyrity/routwatch/issues/new?template=model_report.yml)
مع `routwatch share --redact` يحوّل راوترك إلى ملف تعريف في المحاكي واختبار.

<details>
<summary><strong>الحدود المعروفة</strong></summary>

- بعض البرامج الثابتة ترسل حقول 5G فارغة: تسمّي اللوحة ما وصل بدل اختراع قيم dBm، و`ENDC on`
  يعني أن الراوتر يبلغ عن EN-DC، لا أن ساق NR مثبتة.
- يُستطلَع الراوتر دوريًا؛ فلا شيء أحدث من قراءة واحدة، والعملية المقتولة لا تستطيع إغلاق
  جلستها على الراوتر.
- يقيس اختبار السرعة مسار هذا المضيف عبر الـ CPE، لا رابط WAN للراوتر، ويستهلك بيانات.
- الطوبولوجيا رسم منطقي لا traceroute، وCorrelation توقيت لا سببية.
- يحفظ `routwatch record` إطارات الراوتر فقط، فتُعاد صفحات Network منه على أنها غير مسجلة؛
  أما التسجيل التفاعلي `*` فيحفظها.
- لا تسمّي الحوادث سببًا أبدًا، ولا يرتّب سجل الخلايا الخلايا.

كل سطر، مع ما قيس وعلى أي برنامج ثابت: [`docs/limits.md`](docs/limits.md). حلول المشكلات
الشائعة: [`docs/troubleshooting.md`](docs/troubleshooting.md).

</details>

## الخرائط المعمارية

خمس خرائط مولّدة بـ Archify من الشيفرة، بالإنجليزية والعربية. كل خريطة ملف HTML تفاعلي يعمل
بلا اتصال، مع معاينة PNG.

| الخريطة | العربية | English |
|---|---|---|
| البنية العامة للنظام | [![البنية العامة](docs/diagrams/routwatch-system.png)](docs/diagrams/routwatch-system.html) | [![System architecture](docs/diagrams/routwatch-system.en.png)](docs/diagrams/routwatch-system.en.html) |
| الاتصال بالراوتر | [![الاتصال بالراوتر](docs/diagrams/routwatch-router-communication.png)](docs/diagrams/routwatch-router-communication.html) | [![Router communication](docs/diagrams/routwatch-router-communication.en.png)](docs/diagrams/routwatch-router-communication.en.html) |
| محرك قياس الشبكة | [![محرك القياس](docs/diagrams/routwatch-network-engine.png)](docs/diagrams/routwatch-network-engine.html) | [![Network measurement engine](docs/diagrams/routwatch-network-engine.en.png)](docs/diagrams/routwatch-network-engine.en.html) |
| بنية الرسم | [![بنية الرسم](docs/diagrams/routwatch-rendering.png)](docs/diagrams/routwatch-rendering.html) | [![Rendering architecture](docs/diagrams/routwatch-rendering.en.png)](docs/diagrams/routwatch-rendering.en.html) |
| التسجيل والإعادة | [![التسجيل والإعادة](docs/diagrams/routwatch-recording-replay.png)](docs/diagrams/routwatch-recording-replay.html) | [![Recording and replay](docs/diagrams/routwatch-recording-replay.en.png)](docs/diagrams/routwatch-recording-replay.en.html) |

الالتزام الذي تصفه الخرائط: [`docs/diagrams/README.md`](docs/diagrams/README.md). جولة مكتوبة
في الوحدات: [`docs/architecture.md`](docs/architecture.md).

## التوثيق

الوثائق التفصيلية في `docs/` بالإنجليزية.

| إن أردت أن | اقرأ |
|---|---|
| تثبّته | [`docs/install.md`](docs/install.md) · [`docs/platforms.md`](docs/platforms.md) |
| تضبطه | [`docs/configuration.md`](docs/configuration.md) · [`docs/themes.md`](docs/themes.md) |
| تبحث عن مفتاح | [`docs/keys.md`](docs/keys.md) |
| تقرأ صفحات Network | [`docs/network.md`](docs/network.md) |
| تفهم تبويبات الراديو أو تغيّر النطاقات | [`docs/radio.md`](docs/radio.md) · [`docs/bands.md`](docs/bands.md) |
| تسجّل جلسة وتعيدها | [`docs/recording.md`](docs/recording.md) |
| تعرف كيف تعمل الرسوم وأساليب الرسم | [`docs/charts.md`](docs/charts.md) |
| تستخدمه في سكربت أو في Waybar | [`docs/headless.md`](docs/headless.md) |
| تدقق ما يكشفه الراوتر | [`docs/privacy.md`](docs/privacy.md) |
| تحل مشكلة | [`docs/troubleshooting.md`](docs/troubleshooting.md) · [`docs/limits.md`](docs/limits.md) |
| تقرأ الشيفرة | [`docs/architecture.md`](docs/architecture.md) · [`docs/contracts.md`](docs/contracts.md) |

فهرس كل الوثائق: [`docs/README.md`](docs/README.md).

## خارطة الطريق

صدرت المرحلة الخامسة، ذكاء DNS (DNS Intelligence)، في v0.15.0: تبويب DNS و`dns --measure`
يقيسان محلّل الأسماء الذي يستخدمه هذا المضيف، ويميّزان بين بطء المحلّل وبطء الشبكة.

اتجاهات مخطط لها، بلا تاريخ ولا رقم إصدار موعود:

- **المرحلة السادسة: مساعدة سياقية ومرجع تفاعلي (Contextual Help & Interactive Reference)**:
  مساعدة لكل تبويب ولكل صفحة في Network، قابلة للبحث، مع شرح المقاييس وخطوات المهمة الرئيسية
  لكل صفحة، داخل الطرفية وبلا اتصال. الرسوم التوضيحية للرسوم البيانية مؤجلة.
- **المرحلة السابعة: تفاعل الفأرة والرسوم التفاعلية (Mouse Interaction & Interactive Charts)**:
  دعم اختياري للفأرة في التبويبات والصفوف وعينات الرسوم وعقد الطوبولوجيا، مع بقاء كل إجراء
  على لوحة المفاتيح.

خارطة الطريق كاملة: [`ROADMAP.md`](ROADMAP.md). كل الإصدارات: [`CHANGELOG.md`](CHANGELOG.md).

## المساهمة والشكر والترخيص

شغّل `python3 scripts/check-changes.py` من جذر المستودع لتعرف الفحوص التي يحتاجها تعديلك؛
المستويات وأعداد الاختبارات ومصفوفة CI في [`CONTRIBUTING.md`](CONTRIBUTING.md)، و
[`docs/contracts.md`](docs/contracts.md) يسرد الوعود التي يجب أن يحفظها أي تعديل، ويتحقق منها
`src/contracts.rs` آليًا.

يتبع routwatch ثلاث أدوات بترخيص MIT من
[Matt Hartley (matthart1983)](https://github.com/matthart1983):
[netwatch](https://github.com/matthart1983/netwatch) و
[syswatch](https://github.com/matthart1983/syswatch) و
[diskwatch](https://github.com/matthart1983/diskwatch)، في شكل ملف الإعداد ولوحات السمات
ومخطط `doctor --json`. وتأتي مجموعة الميزات ومعرفة الراوتر من **HManagerPy 2.1.0** الذي كتبه
RoOt-SeC. النسبة الكاملة في [`NOTICE`](NOTICE) و[`docs/credits.md`](docs/credits.md).

الترخيص MIT: انظر [LICENSE](LICENSE) و[NOTICE](NOTICE).

</div>
