"""Writes inputs.json: 100 varied fixture texts (languages, code, short, long).

Run: .venv/bin/python -I py/make_inputs.py
"""
import json
import pathlib

OUT = pathlib.Path(__file__).resolve().parent.parent / "inputs.json"

items = []


def add(cat, text):
    items.append({"id": len(items), "cat": cat, "text": text})


# Short / edge cases
for t in ["", " ", "a", "OK", "?", "42", "😀🎉", "hello", "user prefers dark mode",
          "TODO: fix flaky test"]:
    add("short", t)

# English sentences (memory-like gists and queries)
for t in [
    "What is the tallest mountain in Japan?",
    "The user said they are allergic to peanuts and prefer vegetarian restaurants.",
    "Deploy to production only after the integration tests pass on the staging cluster.",
    "Remember that the quarterly report is due on the first Monday of April.",
    "Alice moved from Berlin to Lisbon in 2023 and now works remotely for a fintech startup.",
    "The build failed because the linker could not find libssl; installing openssl-dev fixed it.",
    "How do I rotate the API keys without downtime?",
    "Customer complained that invoices are rounded incorrectly when VAT is 7.5%.",
    "Meeting notes: agreed to deprecate the v1 endpoint by end of Q3, owners Bob and Priya.",
    "The cat sat on the mat, looked out of the window, and decided that the rain could wait.",
    "Use exponential backoff with jitter for retries; cap the delay at thirty seconds.",
    "Is there a vegetarian option on the menu?",
    "The patient reported mild headaches after increasing the dose to 20 mg.",
    "Our SLA promises 99.95% availability measured monthly, excluding planned maintenance.",
    "I'd rather we didn't schedule anything on Fridays after 3pm.",
]:
    add("en", t)

# Other languages
for lang, t in [
    ("de", "Wer hat das Lied Achy Breaky Heart geschrieben?"),
    ("de", "Berlin ist die Hauptstadt und ein Land der Bundesrepublik Deutschland."),
    ("fr", "Le rendez-vous chez le dentiste a été déplacé à jeudi prochain, 14 h 30."),
    ("fr", "Quelle est la meilleure façon de conserver le pain frais ?"),
    ("es", "El usuario prefiere recibir notificaciones por correo electrónico, no por SMS."),
    ("es", "¿Dónde está la estación de tren más cercana?"),
    ("it", "La riunione di domani è stata annullata a causa dello sciopero dei trasporti."),
    ("pt", "O relatório financeiro precisa ser revisado antes de sexta-feira."),
    ("nl", "De vergadering begint om negen uur in de grote zaal."),
    ("pl", "Proszę pamiętać o zabraniu paszportu na lotnisko."),
    ("cs", "Příliš žluťoučký kůň úpěl ďábelské ódy."),
    ("sv", "Användaren vill ha mörkt läge i alla applikationer."),
    ("fi", "Tämä on testilause suomeksi, jossa on pitkiä yhdyssanoja."),
    ("ru", "Пользователь попросил напомнить ему о встрече в понедельник утром."),
    ("uk", "Київ — столиця та найбільше місто України."),
    ("el", "Η Αθήνα είναι η πρωτεύουσα της Ελλάδας."),
    ("tr", "Toplantı yarın saat onda başlayacak, lütfen geç kalmayın."),
    ("ar", "يفضل المستخدم تلقي الإشعارات عبر البريد الإلكتروني."),
    ("he", "המשתמש ביקש לשנות את שפת הממשק לעברית."),
    ("fa", "جلسه فردا ساعت ده صبح برگزار می‌شود."),
    ("hi", "उपयोगकर्ता को सुबह की बैठक के बारे में याद दिलाएं।"),
    ("bn", "আগামীকাল সকালে মিটিং আছে।"),
    ("ja", "ドイツの首都はどこですか？"),
    ("ja", "富士山は、静岡県と山梨県にまたがる活火山で、標高3776.12 mで日本最高峰の独立峰である。"),
    ("zh", "用户喜欢在晚上阅读技术文档，并且偏好深色主题。"),
    ("zh", "北京是中华人民共和国的首都。"),
    ("ko", "사용자는 매주 월요일 아침에 회의 알림을 받기를 원합니다."),
    ("th", "ผู้ใช้ต้องการให้แจ้งเตือนทางอีเมล"),
    ("vi", "Người dùng muốn nhận thông báo qua email thay vì tin nhắn."),
    ("id", "Pengguna lebih suka menerima pemberitahuan melalui email."),
    ("sw", "Mkutano utaanza saa nne asubuhi kesho."),
    ("ka", "თბილისი საქართველოს დედაქალაქია."),
    ("km", "ភ្នំពេញជារាជធានីនៃប្រទេសកម្ពុជា។"),
    ("mixed", "The Japanese word 木漏れ日 (komorebi) means sunlight filtering through leaves."),
    ("mixed", "Le client a dit: 'please send the invoice in English', merci beaucoup!"),
]:
    add(lang, t)

# Code
for t in [
    "fn main() { println!(\"Hello, world!\"); }",
    "def fib(n):\n    return n if n < 2 else fib(n - 1) + fib(n - 2)\n",
    "SELECT id, name FROM users WHERE created_at > now() - interval '7 days' ORDER BY name;",
    "const sum = (xs) => xs.reduce((a, b) => a + b, 0);\nexport default sum;",
    "git rebase --onto main feature~3 feature && git push --force-with-lease",
    "#include <stdio.h>\nint main(void) { int x = 0; for (int i = 0; i < 10; i++) x += i; printf(\"%d\\n\", x); }",
    "impl<T: Clone> Stack<T> {\n    pub fn push(&mut self, v: T) { self.items.push(v); }\n    pub fn pop(&mut self) -> Option<T> { self.items.pop() }\n}",
    "{\"name\": \"agent-memory\", \"version\": \"0.1.0\", \"dependencies\": {\"candle\": \"0.11\"}}",
    "kubectl -n prod rollout restart deployment/api && kubectl -n prod rollout status deployment/api",
    "error[E0502]: cannot borrow `v` as mutable because it is also borrowed as immutable",
    "func handler(w http.ResponseWriter, r *http.Request) { fmt.Fprintf(w, \"ok\") }",
    "<div class=\"card\"><h2>{{ title }}</h2><p>{{ body }}</p></div>",
]:
    add("code", t)

# Medium paragraphs (~60-150 tokens)
PARA_EN = (
    "The incident started at 02:14 UTC when the primary database ran out of disk space. "
    "Writes failed for eleven minutes until the on-call engineer expanded the volume and restarted "
    "the replication. Root cause: a background job wrote verbose debug logs to the data partition. "
    "Follow-ups: move logs to a separate volume, alert at 80% disk usage, and add a runbook entry."
)
PARA_DE = (
    "Die Kundin hat angerufen, weil ihre letzte Bestellung unvollständig geliefert wurde. Es fehlten "
    "zwei Artikel, die laut System bereits versandt waren. Wir haben eine Ersatzlieferung veranlasst "
    "und ihr einen Gutschein über zehn Euro angeboten. Sie bevorzugt Kontakt per E-Mail am Vormittag."
)
PARA_ZH = (
    "项目会议决定将发布日期推迟两周，以便完成安全审计和性能测试。负责人要求每个团队在周五之前提交风险评估，"
    "并在共享文档中更新进度。用户反馈显示，新界面的加载速度明显提升，但搜索功能仍需改进。"
)
PARA_CODE = (
    "use std::collections::HashMap;\n\n"
    "/// Counts words in a text, case-insensitively.\n"
    "pub fn word_counts(text: &str) -> HashMap<String, usize> {\n"
    "    let mut counts = HashMap::new();\n"
    "    for word in text.split_whitespace() {\n"
    "        let w = word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();\n"
    "        if !w.is_empty() {\n"
    "            *counts.entry(w).or_insert(0) += 1;\n"
    "        }\n"
    "    }\n"
    "    counts\n"
    "}\n"
)
PARA_ES = (
    "Durante la reunión del equipo se acordó migrar el servicio de autenticación a la nueva "
    "infraestructura antes de fin de mes. Carlos se encargará de las pruebas de carga y Lucía de la "
    "documentación. El presupuesto adicional para servidores fue aprobado por la dirección."
)
for cat, t in [("para-en", PARA_EN), ("para-de", PARA_DE), ("para-zh", PARA_ZH),
               ("para-code", PARA_CODE), ("para-es", PARA_ES)]:
    add(cat, t)

# Long inputs (200-700+ tokens; anything past 512 is truncated, as the server does)
add("long-en", " ".join([PARA_EN] * 3))
add("long-en", " ".join([PARA_EN] * 8))  # > 512 tokens: exercises truncation
add("long-de", " ".join([PARA_DE] * 4))
add("long-zh", "".join([PARA_ZH] * 5))
add("long-code", "\n".join([PARA_CODE] * 4))
add("long-mixed", " ".join([PARA_EN, PARA_DE, PARA_ZH, PARA_ES, PARA_CODE]))
add("long-es", " ".join([PARA_ES] * 6))
add("long-mixed", " ".join([PARA_ZH, PARA_EN] * 4))

# Pad to 100 with gist-like varied sentences
FILL = [
    "Prefers concise answers with code examples in Rust.",
    "The staging database password was rotated on 2026-11-30.",
    "Kubernetes pods were OOM-killed after the cache size was doubled.",
    "Il preferisce le riunioni brevi, al massimo trenta minuti.",
    "Der Server läuft auf Debian 13 mit 32 GB RAM.",
    "Les tests d'intégration prennent environ douze minutes.",
    "部署脚本需要 root 权限才能写入 /etc 目录。",
    "テストが失敗したのはタイムゾーンの設定が原因でした。",
    "Ошибка возникает только при включённом кэшировании.",
    "The vector index is rebuilt nightly at 03:00 local time.",
    "Bob is the owner of the billing service; escalate outages to him.",
    "When summarising, keep the original numbers and units.",
    "https://example.com/docs/api/v2/users?page=3&sort=desc#pagination",
    "user@example.com reported the bug via the support form.",
    "Σ(x_i - μ)² / (n - 1) is the sample variance.",
]
i = 0
while len(items) < 100:
    add("fill", FILL[i % len(FILL)])
    i += 1

assert len(items) == 100, len(items)
OUT.write_text(json.dumps(items, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
print(f"wrote {len(items)} inputs to {OUT}")

# Long inputs (about 1,000 to 2,500 tokens) for the long-context check at 2,048 tokens.
long_items = [
    {"id": 0, "cat": "long-en", "text": " ".join([PARA_EN] * 25)},
    {"id": 1, "cat": "long-mixed", "text": " ".join([PARA_EN, PARA_DE, PARA_ZH, PARA_ES, PARA_CODE] * 6)},
    {"id": 2, "cat": "long-code", "text": "\n".join([PARA_CODE] * 14)},
    {"id": 3, "cat": "long-de", "text": " ".join([PARA_DE] * 12)},
]
LONG = OUT.with_name("inputs_long.json")
LONG.write_text(json.dumps(long_items, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
print(f"wrote {len(long_items)} long inputs to {LONG}")
