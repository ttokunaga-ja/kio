# 10 Operations (横断規約と運用)

この文書は、実装・UI・運用へ落とすときに問題になりやすい点を補足する。

> 製品のポジショニング・対象利用者は [01-positioning.md](01-positioning.md)、MVP の範囲は [09-mvp-scope.md](09-mvp-scope.md) を参照する。

MVP は **「Evidence-grounded local knowledge archive」としての最小完全系** として扱う。「全部入りの Git for knowledge」を目指さない。詳細は [01-positioning.md §5](01-positioning.md)。

---

# 1. 初回スキャン前の承認

Kio はデフォルトで全 indexed scope を検索対象にし、全ファイルを管理対象にする。ただし、初回スキャンでは、対象範囲 preview、除外提案、明示承認を必須にする。

目的はデフォルト全管理を弱めることではない。Kio が単なる検索インデックスではなく、原本を content-addressed object として保存する知識アーカイブであることを、ユーザーが理解したうえで開始するためである。

必須フロー:

```text
kio init
  ↓
候補 scope を探索
  ↓
対象フォルダ / 推定ファイル数 / 推定容量 / 大容量ファイル / 除外候補を preview
  ↓
.kioignore / 設定を調整
  ↓
再 preview
  ↓
明示承認
  ↓
raw object 保存、Markdownize、Embedding、index 更新を開始
```

preview では、少なくとも次を表示する。

```text
root path
included scopes
excluded scopes
estimated file count
estimated total bytes
large files
hidden directories
build/cache/vendor candidates
network transmission policy
adapter execution mode
estimated markdownize cost (USD)
estimated embedding cost (USD)
estimated completion under current budget cap
```

コスト概算は、現行 `tools.toml` の `[pricing]` 単価表 ([07-adapter-spec.md §4](07-adapter-spec.md) — 単価の正本は tools.toml であり tool-lock ではない) × 推定ページ数 / トークン数から算出する **桁の目安** であり、保証ではない。概算合計が当月の effective budget cap ([04-pipeline.md §5.4](04-pipeline.md)) を超える場合、preview は承認前に警告し、cap 内での推定完了時期 (月数) とあわせて次の選択肢を提示する。

```text
Estimated AI enrichment cost: ~$210 (markdownize ~$180, embedding ~$30)
Current budget cap: $50/month → estimated completion: 5 months
Options:
  [1] ベースライン index のみで開始 (コスト $0。AI 強化は後から)
  [2] 除外 (.kioignore) を調整して再 preview
  [3] budget cap を変更
  [4] このまま続行 (cap 到達時に AI 強化タスクは paused)
```

ベースライン index ([07-adapter-spec.md §2.1](07-adapter-spec.md)) は、**明示承認後の実行において** online 強化タスクの成否・budget 状態に依らず先に完了するため、承認初日の検索は成立する。**[2] / [3] の再調整中は raw object 保存を含む一切の取り込みを開始しない** — 上記フローの「明示承認 → 開始」が正 (承認前に archive しない)。

除外候補は提案であり、ユーザーの承認なしに自動除外しない。唯一の例外は secrets 系パターン
(§1.1 Tier A) で、これは built-in デフォルト除外として最初から「除外済み」状態で preview に
表示され、取り込むにはユーザーの明示的な解除操作 (対話承認時の個別選択、または .kioignore の
negation 記述) が必要である。`--yes` はこの解除を行えない ([06-cli-spec.md §2](06-cli-spec.md))。

```text
Suggested exclusions:
  node_modules/     build/cache candidate
  target/           build output candidate
  .git/             VCS internal metadata
  *.tmp             temporary file
  *.cache           cache file
  video.mp4         large file: 8.2GB
```

secrets 系はデフォルト除外・警告として別枠で表示する。

```text
Excluded by default (secrets, Tier A):
  .env              environment file
  .ssh/             SSH keys directory
  cert.pem          private key / certificate

Sensitive candidates (Tier B, 取り込み予定・要確認):
  db_credentials.yaml   filename matches *credentials*
  api_tokens.md         filename matches *token*
```

非対話環境では、承認済み scope または `--yes` / `--approve` のような明示オプションがない限り、`kio index` は失敗させる。

承認記録には、少なくとも次を残す (**保存先 = `.kio/scope.json` の `scan_approval` key** — schema 検証
対象 §11.3。adapter 単位の network opt-in 承認 `approvals[]` ([07-adapter-spec.md §3](07-adapter-spec.md))
とは別 key)。

```text
scope_id
root_path
approved_at
actor
approval_method        # interactive | approve | yes
kio_version
effective_ignore_hash
estimated_file_count
estimated_total_bytes
estimated_markdownize_usd
estimated_embedding_usd
```

承認後の index は二段で進む ([04-pipeline.md §5](04-pipeline.md)): ベースライン index が先に完了し、AI 強化 (Markdownize / Embedding) は budget guardrail の管理下で後段として進む。AI 強化が未完了・paused の間、その状態を隠してはならない。

- `kio status` は AI 強化の進捗 (done / pending / paused 件数) と paused の理由 (budget / auth / tier_b_approval) を表示する (rate limit は paused ではなく pending + next_retry_at として表示 — [04-pipeline.md §5.2](04-pipeline.md))
- 照合が恒久不能な in-flight Batch job (資格情報喪失等) は **stalled** として表示し続ける。脱出路は
  `kio batch abandon` のみ (自動では何も変更しない — [04-pipeline.md §5.8](04-pipeline.md))
- 検索レスポンスは index が部分的なとき `index_status` を返す ([05-runtime.md §1.7](05-runtime.md))

## 1.1 Secrets デフォルト除外 (built-in ignore template)

Kio は secrets 系ファイルの取り込み・オンライン送信事故を防ぐため、built-in の除外テンプレート
を同梱する。パターンは 2 段階に分ける。

**Tier A (デフォルト除外)**: 拡張子・ファイル名から secrets とほぼ確実に判定できるもの。
system directory (§4 の走査境界既定) も Tier A 相当の built-in 除外に含め、**OS 別の対象パターンは
built-in template に列挙し、その template の版を `effective_ignore_hash` の入力に含める** (パターン
更新が承認記録の同一性判定に反映されるように)。
初回 preview で「除外済み」として表示され、取り込むには明示解除が必要。

```text
.env
.env.*
*.pem
*.key
*.p12
*.pfx
id_rsa*
id_ecdsa*
id_ed25519*
*.keystore
.ssh/
.gnupg/
.aws/
.kube/config
.docker/config.json
.netrc
.npmrc
.pypirc
*.tfstate
*.tfstate.*
```

**Tier B (警告のみ)**: 名前ベースで機微の可能性があるが誤検出も多いもの。取り込み対象に
含めるが、初回 preview の「機微ファイル候補」欄に列挙してユーザー確認を促す。

```text
*credentials*
*secret*
*token*
*apikey*
*password*
```

規約:

```text
1. テンプレートは Kio 本体に同梱し、バージョンを effective_ignore_hash の入力に含める
2. Tier A の解除は、対話承認時の個別選択 または .kioignore の negation (!pattern) のみ
3. --yes は Tier A の解除・Tier B 警告のスキップを行えない (06-cli-spec.md §2)
4. テンプレートの追加・変更は本節の更新を伴う (破壊的変更扱い)
```

**承認後に追加されたファイルの扱い**: scope 承認は初回一回だが、承認後にフォルダへ追加された
ファイルが secrets パターンに一致する場合は自動処理を保留する。

```text
Tier A 一致の新規ファイル:
  取り込み自体を保留 (quarantine)。CAS 保存・snapshot への取り込みを行わない。
  kio status に「取り込み保留 (secrets 候補)」として表示し、
  取り込みには対話確認 または .kioignore の明示編集を要する。
  対話確認による取り込みは当該 raw_hash の取り込みとして完結する (再確認は内容変更 =
  新 raw_hash の時のみ — 変更版を再 quarantine するのは意図的な保守既定)。

Tier B 一致の新規ファイル:
  ローカル取り込み (CAS 保存・ローカル index) は行うが、online_api Adapter への
  送信 task は **paused (hold_reason=tier_b_approval — [04-pipeline.md §5.2](04-pipeline.md))**
  として保留し、kio status に表示する。
  対話確認 (kio index の実行時プロンプト) で一括承認できる (承認 = paused 解除)。

非一致の新規ファイル:
  従来どおり自動取り込み (デフォルト全管理を維持)。
```

---

# 2. 容量より利便性を優先する

Kio は、容量効率よりも知識を失わないこと、あとから検索・履歴探索・復元できることを優先する。

したがって、全ファイル管理をデフォルトとする方針は維持する。動画・巨大PDF・画像・Officeファイルも、ユーザーが明示的に ignore しない限り管理対象に含める。例外は secrets 系の built-in デフォルト除外 (§1.1 — 不可逆な漏洩リスク) と、§4 の走査境界既定 (system directory / VCS repo root / placeholder 等 — 安全側の既定であり容量目的ではない) のみ。

ただし、プロダクトはこの事実を隠してはならない。

```text
Kio は検索インデックスだけでなく、原本ファイルを content-addressed archive に保存します。
各 `.kio` が管理するのはその `.kio` が置かれたフォルダ直下のファイルのみです。
サブフォルダのファイルは (そこに `.kio` があるか否かに関わらず) 親 `.kio` は取り込みません。
対象ファイルを含むサブフォルダには子 `.kio` が作られ、独立したスコープとして管理されます
(§4 の既定により VCS repo root 配下には作られません)。
同じ `.kio` 内では同じ内容を重複保存しません。
別フォルダの別 `.kio` に同じ内容のファイルが存在するのは、ユーザーが意図的に複数フォルダへ
同じファイルを配置した場合に限られ、その場合はフォルダ単位の独立性を優先して重複保存します。
```

必要な表示:

```text
推定追加容量
`.kio` 内 dedup 後の保存見込み
別 `.kio` 間で重複する可能性のある容量 (ユーザーが複数フォルダへ同じファイルを配置している場合のみ発生)
大容量ファイル一覧
現在の空き容量
ディスク枯渇リスク
除外候補
```

ディスク枯渇が予測される場合、Kio は勝手に対象範囲を狭めない。続行、除外、延期、中断をユーザーに選ばせる。

---

# 3. Scope Registry (= cache only, NOT truth)

Kio は二層構造をとる。知識内容、scope の所属、管理 policy の正本は各フォルダ直下の `.kio` に閉じる。
ただし device-private な egress grant / trust と中央 ledger は別の運用正本であり、scope のコピーや
registry から再構築しない。device-local な scope_registry と global aggregator は検索キャッシュに過ぎない。

```
truth = folder-local .kio
  raw object / normalized / chunks / commits / refs
  purge の単位

cache = scope_registry
  検索の探索対象一覧、stale 検出
cache = aggregator
  全 scope の chunk (live + 過去) の read replica (横断検索の採点・候補選択)
  権限状態の横断投影 (投影のみ — 送信 gate の判定には用いない)
```

実装では、device-local な scope registry を明確に持つ。

保存先:

```text
~/.local/share/kio/scope-registry.sqlite
```

registry schema:

```sql
CREATE TABLE scopes (
  scope_id TEXT NOT NULL,
  kio_path TEXT NOT NULL,
  root_path TEXT NOT NULL,
  participates_in_global_search INTEGER NOT NULL DEFAULT 1
      CHECK (typeof(participates_in_global_search) = 'integer'
             AND participates_in_global_search IN (0, 1)),
  indexed INTEGER NOT NULL DEFAULT 0    -- scope 索引を構築済み（aggregator の複製対象として列挙可能）
      CHECK (typeof(indexed) = 'integer' AND indexed IN (0, 1)),
  last_seen_at TEXT NOT NULL,
  PRIMARY KEY (scope_id, kio_path)
);
```

運用規約:

- WAL モード + busy_timeout 5000ms で複数プロセスの書き込みを直列化する
  ([05-runtime.md](05-runtime.md) 同時実行規約)
- EvidenceReadOnly の registry 解決は source registry を SQLite で直接開かない。main / `-wal` /
  `-shm` を NOFOLLOW・regular・identity・size・SHA で前後観測し、private TempDir へ main と
  存在する WAL だけを copy して query_only reader を開く。3 leaf の presence を含む比較が崩れた
  場合は stable-or-fail（formal atomic snapshot の主張ではない）で停止する。main / `-wal` / `-shm` の
  **全 3 leaf が absent** の場合だけが no-create cache miss であり、main absent + sidecar present は
  unsafe integrity。unsafe leaf・上限超過・usable identity欠如、private owned copyのidentity/内容不一致、
  または source 再観測が一致した owned copy の SQLite integrity failure は
  `KIO-E-REGISTRY-SNAPSHOT-UNSAFE-001` / exit 4。regularなsource leafのpre/open/post identity・size変化は
  sidecarの同時更新としてbounded retryで再観測し、source presence/identity/size/hash
  drift・busy・retry exhaustion・temp I/O・integrity を確定できない private snapshot read-open-query
  failure は `KIO-E-REGISTRY-SNAPSHOT-001` / exit 3。これらを hint / CWD fallback や scope status に
  落とさない。
- upsert は `(scope_id, kio_path)` を key に行い、`indexed` は単調 (MAX) にのみ更新する。`root_path` /
  `kio_path` は canonical 形で保存する (規則の正本 = [05-runtime.md §1.8](05-runtime.md): 絶対化 →
  lexical 解決 → 末尾 separator 除去 → realpath、比較は byte 単位)
- **stale 登録の退役**: `.kio` を削除して同じ path で `init` し直すと新しい `scope_id` が採番される
  (scope_id は init 時採番の ULID、[03-data-model.md §2](03-data-model.md))。upsert の直前に、同一
  `kio_path` で `scope_id` が異なる行を削除する。**逆方向 (scope の移動) も同様に退役する**: 同一
  `scope_id` を新しい `kio_path` で観測 (再発見) したら、同一 scope_id の旧 path 行を削除する —
  **ただし旧 path がなお到達可能 (存在し有効な `.kio`) な場合は move と認定せず、削除しない**。
  同一 scope_id の複数 live path は clone 併存であり、**fail-closed で扱う**: global search は当該
  scope_id を skip して `excluded_scopes` に `KIO-E-REGISTRY-DUP-001` の理由付きで記録し、pointer 解決は
  候補一覧 error とする ([08-evidence-pointer-spec.md §3.1](08-evidence-pointer-spec.md) — purge 状態の
  異なる clone へ黙って解決しない)。どちらを残すかはユーザーの dedupe に委ねる —
  stale 行 (到達不能な旧 path) を放置すると、default 横断検索が毎回 skip して恒常的に partial (exit 3)
  になり、その行経由の Evidence Pointer は `KIO-E-EVIDENCE-SCOPE-UNREACHABLE-001` になる — これが退役の
  理由。**再 init・再発見のどちらも起こらない恒久消滅** (ドライブ撤去・`.kio` ごとの削除等) の
  stale 行は、`kio repair registry-prune` (確認プロンプト付き — 到達不能行を列挙し、live clone
  検査 (上記) に該当しない行のみ削除。[06-cli-spec.md §1](06-cli-spec.md)) で退役できる —
  registry は検索キャッシュであり、削除しても truth は失われない (scope が再出現すれば再発見で
  再登録される)。live 重複はこれとは別で、上記のとおり fail-closed (search skip + 解決 error) で扱い、
  黙って二重に返すことはない。**live 重複が解消するまでは、当該 scope_id での書き込み系コマンドと
  online タスク起動 (相 1) も `KIO-E-REGISTRY-DUP-001` で fail-closed とする** — device-global
  `batch_requests` の行 (PK に scope_id) を複数 clone が共有し、回復・終端・課金の帰属が混線するため
  ([04-pipeline.md §5.8](04-pipeline.md))。dedupe 後に再開する。
  **複合状態の優先順位 (全コマンド共通の preflight 順序)**: **(0) `kio_format_version` 互換判定
  (§11.5 — current `KIO_FORMAT_VERSION` と完全一致しない store は、全 command で KIO-E-STORE-VERSION-001 / exit 8。
  §11.3 の「schema validation より先」と同じ原則で、他のすべての検査に先行する)** →
  (1) purge journal / epoch 検査
  ([05-runtime.md §3.5](05-runtime.md)) → (2) registry live 重複 (KIO-E-REGISTRY-DUP-001) →
  (3) index 可用性 (KIO-E-INDEX-REBUILDING-001) → (4) command 固有の検査。**(3) は復旧・初期化
  コマンド自身 (`kio repair rebuild-db`・index 未作成時の初回 `kio index`) には適用しない** —
  復旧経路を preflight でブロックすると index 喪失後に恒久停止する。`kio status` も拒否対象外
  (journal active 等を拒否せず状態として表示 — [05-runtime.md §3.5](05-runtime.md))。同時成立時は先順の
  error を返す。multi-scope の `excluded_scopes.reason` は command-wide の format-version gate を
  通過した後の (1)〜(4) だけを同順で決定し、version 不一致を scope 除外へ変換しない (実装順に
  依存させない — purge 再開・dedupe・rebuild のどれを先に行うべきかを automation が一意に
  判断できる)。読取系は
  この順序を**冒頭 1 回**適用し、その時点の registry / index 状態を線形化点とする — 返却直前の
  再検査は**冒頭で保存した開始値との不変比較**を固定順で行う: (1) purge journal 不在 →
  (2) purge epoch = 開始値 → (3) lifecycle counter = 開始値 (**counter が最終の線形化点**)。
  いずれかの不一致で結果を破棄し retryable (exit 3) — 比較対象は常に開始値であり、最新
  last_lifecycle_epoch との再照合ではない ([05-runtime.md §6](05-runtime.md) — 不可逆副作用と
  旧 cursor 受理の防止が目的)。検査後の DUP / REBUILDING の状態変化は次回実行で拾う
  (fail-closed の再適用はしない)。
  registry は cache なので削除は解決系には安全 (live scope は自分を再登録する)。**ただし live 重複の
  検出 (DUP gate) も registry に依存するため、削除直後は gate が一時的に盲目になる** — 各 clone の
  次回使用で再登録され次第回復する既知の窓 (削除を dedupe の手段にしない)
- device data / cache / state の保護は [Kio 作成物の保護](#43-kio-created-object-boundary) に従う。
  registry / cost-ledger / logs は利用パターンとスコープ地図を含む。


### 不変条件 (cache vs truth)

```text
1. scope_registry / aggregator のみを更新して `.kio` の状態が変わる実装は禁止。**反映順序は「各 scope の索引 → aggregator」** — 逆順は検索に出るのに開けない結果を作る ([05 の検索契約](05-runtime.md#18-複数-scope-横断検索-multi-scope-search))。
2. scope_registry / aggregator 喪失は再構築可能 (各 `.kio` を rescan)。**「欠損中も動作」は要求しない** — 正しい挙動は検索を fail-closed とし、次の writer / repair が完全射影を再公開することである (03-data-model.md §4 不変条件 2)。読取り時の lazy refresh は行わない。
3. `.kio` 喪失は復旧不能 (registry・aggregator には正本データがない)。
4. 検索結果メタには「正本の `.kio` パス」を必ず含める。
5. raw object の所有権・dedup は scope_registry でグローバル化しない。
   各 `.kio/objects` 内に閉じる (横断 dedup を諦めた帰結。03-data-model.md §3)。
6. aggregator は安全性判定の最終権限を持たない (05-runtime.md §1.8 手順 3)。
7. aggregator は liveness 判定を再実装しない (解決済みの答えだけを複製する)。**検索が読む索引は aggregator ただ 1 つ** — scope 数によらず各フォルダの `.kio/index/sqlite.db` を `kio search` が引くことはない。**射影の範囲は live + 過去の全 chunk** であり、生存で絞るのは `WHERE` 句である。
8. 権限の書き込みは常に `.kio` へ。aggregator は投影のみ。
```

**aggregator は cache root (`$XDG_CACHE_HOME/kio/aggregator.sqlite`) に置く** — data root ではない。
バックアップ対象外でよく、消しても writer / repair が各 `.kio` から再射影できる (§7.5.2 の backup 例に含めない)。欠損中の `kio search` は source SQLite に fallback しない。

scope registry は共有 `.kio` の正本ではない。フォルダ移動や外部ドライブ切断時は、`scope.json` の `scope_id` を使って再発見または stale 扱いにする (`folder_id` は同概念の旧称であり廃止)。

---

現行 policy の判断では、scope と各祖先の設定・`.kioignore` を保持済み directory handle から読み、
各 scope 内の規則順を適用する。祖先による拒否を子の
negation で解除できない。除外された subtree の既存行や保留タスクにも現在の拒否を適用する。
`index`（preview を含む）と両モードの `reindex` は、scope が許可されない場合、write recovery や索引変更の
前に停止し、既存の HEAD・manifest・履歴を保つ。通常のファイル単位の Ignore は対象ファイルだけを除外する。
index と再生成 reindex は journal・HEAD・manifest の公開直前と no-op 成功直前にも policy を検証する。
変更を検出したら公開せず、既に準備した immutable object は到達不能のまま残り得る。
検索では現在の policy で絞ってから候補数を制限し、policy が変わった cursor の再利用を拒否する。
policy の同一性は scope の所属、設定・Ignore の内容、秘密と制御パスの規則、ファイルシステムの
大文字小文字の扱いで判定する。
OCR、document/query embedding、rerank は送信 admission の直前に、watcher の処理を待たず
[Adapter の送信境界](07-adapter-spec.md#3-ネットワーク送信原則と-opt-in-正本) に従って現在の権限を検証する。外部エディタによる検証後の policy 変更との原子性は保証しない。

# 4. フォルダごとの `.kio` 運用

v1 の到達要求は、ignore されない全子フォルダ（空フォルダを含む）を自動発見し、`.kio` を自動作成して
独立 scope として管理できることである。root からの native OS event を契機に reconciliation し、手動
`kio index` は同じ engine を使う。起動・再接続・event overflow の後と定期 fallback は rescan して
取りこぼしから回復する。event stream は最適化であり egress grant を与えず、directory size/mtime は再帰的な
完全性の証明ではない。子作成専用の遅延保証と一般的でない filesystem の対応範囲は未確定である。
照合の既定値は [変更検知](12-change-detection.md#4-再照合と中断からの復旧) を参照する。

`.kio` は明示 root と、管理済み親が retained handle で発見・検証した直接の子にだけ作る。discovery は空フォルダも
対象にし、各 child はその直接の親だけが enrollment する。

推奨:

```text
kio init は利用者が選んだ root の .kio だけを作る
kio index / watch の reconciliation は、空を含む eligible な直接 child を retained handle で作成・再検証する
独立 root、policy 除外、identity 不一致、symlink / junction / reparse point は child に採用しない
child の管理開始は egress grant を作らない
```

親のローカル管理許可は、空を含む将来の非除外の子にも適用する。子の管理可否は、明示 root までの
直接の親子関係、双方の enrollment token、scope ID、元の canonical path と実体が一致する場合に
確定する。registry は欠落した親の代わりに使えない。独立 root、移動・コピー・失効・中断等により
所属が確定しない child を自動採用せず、別 volume は明示 root として管理する。
大文字小文字の扱いは管理を許可したファイルシステムの実体に結び付ける。search と preview は probe を作らない。

管理・回復レコードの物理 ID は JSON の固定幅小文字 hexadecimal string とする。
`device`、`inode`、`file_index` は 16 桁、`volume_serial_number` は 8 桁とする。
数値、符号付き、大文字、幅の異なる表現を拒否する。

### 4.1 Child initialization の中断・取消

親は child の basename ごとに一件の未完了初期化を `child-initializations/<ULID>.json` に保持する。
private journal の上限は 1,024 件、
合計 8 MiB、一件 64 KiB である。現在の Ignore が対象を拒否している間はその child を保留し、
他の child は処理できる。再開には現在の policy に加え、元の child、enrollment と private stage の
一致が必要である。stage が失われたり置き換えられたりした場合は拒否する。

`repair cancel-child-initialization` が退役できるのは指定した operation ID の未公開かつ親所有の private stage
だけである。stage の退役前にその stage の検証済み case probe だけを除く。child root や利用者のファイルは
削除しない。取消の `Prepared`・`Quarantined`・`Removed` を耐久記録し、中断後の自動回復は明示済みの取消だけを続ける。
child の退役は親の索引を一度参照し、対象ごとに独立して行う。
公開済みの pending `.kio` は取消対象外で、現行 policy が許すときに通常の初期化を再開できる。

### 4.2 Atomic publication と explicit root bootstrap

一ファイルの公開・削除に使う owner-private の `.kio-atomic` と恒久 gate は、
`.kio` または固定済みの private stage の下に限る。
未公開 write の残骸は破棄だけを許し、hardlink を拒否する。create-only の公開は既存ファイルを上書きしない。
削除では、対象を隔離する前に所有者・対象・親チェーン・元ファイルの物理 ID と正確な内容を結び付ける意図を
耐久記録する。再開時に実体と内容を照合し、不一致なら変更せず拒否する。Windows では他の利用者が所有する
作業ファイルの削除を名前の変更前に拒否し、既存ファイルの ACL を変更しない。
作業ツリー復元の回復は、その操作が指定した `.kio` owner に限る。
読み取り専用の検査は回復領域の作成・lock の取得・後片付けを行わない。

明示 root の初期化は `.root-init-journal.json` と恒久の `.root-init-gate` で直列化し、
正確な記録を検証できるまで通常の管理操作を拒否する。通常の初期化は直近の親だけを認証し、その lease を保持する。
初期化前の状態からやり直せるのは初期化記録のない空の新規 store だけである。
保持済みの scope root 上の一時ファイルは固定名 `.kio-case-probe` のみに限る。固定内容と一致する場合に
限って再使用し、別の内容の probe 残骸は fail-closed とする。読み取り専用操作は初期化用の状態や probe を
作成・lock・cleanup しない。
既存の不明な store・旧形式・非空の unmanaged store はそのまま拒否する。

新しい root の `init --independent` は、観測した直近の親との関係を示して確認を求める。
親が読めない場合や enrollment が不明な場合は、その不確かさを表示する。確認済みの独立 root は
親の変更権限を取得せず、親の enrollment・bytes・履歴を保つ。通常の探索で child として取り込まれない。既存 Child の切離しや失われた child store
の回復で親の enrollment を変更する場合は、元の enrollment と親の権限を排他的に確認する。
切離しは親の lease を保持し、その enrollment だけを退役させ、独立した identity を記録する。
詳細は [root registration](06-cli-spec.md#root-registration) に従う。
不一致や不明な関係は修復を求めて拒否する。子・親の利用者ファイルを削除しない。

### 4.3 Kio-created object boundary

Kio が作成する `.kio` とその内容、device data・cache・state、credential・trust・台帳・backup、
一時ファイル・query cache・renderer scratch は、現在の利用者が所有する private storage とする。
Unix では作成時にディレクトリを `0700`、ファイルを `0600` とし、検証時にも owner-only を要求する。
追加の ACL でこの保護を弱めない。OS 管理者の権限を理由に別所有者の Kio 作成物を受理しない。
Windows では owner-only の保護された DACL を要求する。AppContainer で起動する renderer の一時領域に限り、
当該 invocation の SID へのアクセスをその寿命中に許可する。owner、DACL、SID、対象の identity を検証し、
終了・回復時に追加権限を退役させる。Windows Office の一時領域では owner の ACE だけを実行中の子ファイルへ
継承させ、Job 停止後に保護された owner-only DACL に戻す。Office 自体は呼出し元ユーザーのアクセス権で動作する。
Windows Office の Job 制限と残余リスクは [Adapter 仕様 §5.1](07-adapter-spec.md#51-prepare) を参照。

読み取り専用操作も、使用前に所有者・アクセス権・実体を検証する。別の所有者、他の利用者に書込み・
削除・権限変更を許すアクセス、symlink / reparse point、検出したすり替えは拒否する。private file は
単一リンクでなければならない。
root の binding、保持済み実体からの no-follow open、identity の再検証を通じ、管理開始時に指定した
root と同じツリーにアクセスを限定する。検出した差替え先はたどらない。利用者のフォルダや Kio が作成して
いない祖先の ACL・mode・owner だけで可否を決めず、それらの権限は変更しない。
同一 OS アカウントによる操作や、書込み可能な祖先での他者による削除に対する保護は範囲外である。
service や renderer の実行コードと置換防止には、個別の trust 条件が適用される。
CLI の拒否コードは [Kio-created object protection](06-cli-spec.md#kio-created-object-protection) を参照する。

走査境界の既定は以下のとおり。緩和は設定で明示する。

```text
symlink               lstat 基準で検出し、**追跡しない** (skip + status 表示)。scope 外への
                      参照・循環を構造的に排除する。**判定と open の TOCTOU も閉じる**: 取り込みの
                      open は scope root の dirfd からの相対 open + `O_NOFOLLOW` 相当で行い、
                      open 後の fstat で regular file・同一 device/inode を検証する (lstat 判定後の
                      symlink 差し替えで scope 外 bytes を取り込まない)
hardlink              通常ファイルとして扱う (同一 inode でも path ごとに別実体 — dedup は
                      content hash が自然に吸収する)
外部ドライブ          mount 済みなら通常フォルダと同じ。unmount 中の path は missing 扱い
                      ([03-data-model.md §8](03-data-model.md) の files status)
クラウド placeholder  内容を hydrate しない (placeholder のまま skip + status 表示 —
                      勝手なダウンロードで帯域・容量を消費しない)
権限のないフォルダ    fail-closed: skip + status 表示 (エラーで走査全体を止めない)
hidden directory      OS の hidden 属性・dotfile は通常どおり対象 (除外は .kioignore / Tier A で
                      行う — 隠しであることは機微性の根拠にしない)
system directory      built-in ignore (Tier A 相当) に含め既定除外
.kio 自身             ignore 評価より前に必ず prune (自己再帰の禁止)
VCS リポジトリ root   既定で子 .kio を生成しない。既存子 .kio を grandfather する分岐は置かない ([03-data-model.md §3](03-data-model.md))
```

---

# 5. 物理レイアウト統一

内部正本は immutable manifest CAS と `.kio/objects/normalized_unit_objects/` (full NormalizedUnitObject CAS)
に統一する ([03-data-model.md §2.1](03-data-model.md))。path-named `.kio/objects/normalized_units/` は current
working projection であり、全文 Markdown は unit を決定論的に結合した
view (再生成可能な cache) であり正本ではない。

過去メモにある `.kio/normalized/` は、bootstrap 時の簡略表記または仮想表示パスとして扱う。実装・契約ドキュメントでは、hash ベースの object store を正とする。

```text
truth:
  .kio/objects/manifests/ab/cd/<manifest64>
  .kio/objects/normalized_unit_objects/ab/cd/<unit-object64>

materialized view (cache):
  .kio/objects/normalized_units/ab/cd/<raw64>.<tool64>.g<gen>/  # retained current .kio で解決する runtime view
  .kio/objects/normalized/ab/cd/<raw64>.<tool64>.g<gen>.<manifest64>.md

virtual view:
  report.pdf.md
```

`<raw64>` / `<tool64>` は論理 hash (`sha256:<64 lowercase hex>`) の digest 部分のみを使う
canonical physical basename である。Windows で無効な `:` を物理名に含めず、論理 hash、JSON、refs、
Evidence URI の identity は変更しない。物理 object は読み書きともにこの canonical 名の 1 表現のみで
解決する — 同一 identity に対する第二の物理表現は存在しない ([03-data-model.md §2](03-data-model.md))。
task journal の normalized output はこの physical path ではなく `normalized:<raw64>.<tool64>.g<gen>` の portable taskref である。`raw64` は task `input_hash`、`tool64` は task `tool_profile_hash` と一致する lowercase digest-only hex、`gen` は leading zero の無い canonical decimal でなければならない。absolute / relative pathref は mutation 前に拒否し、旧 pathref の compatibility reader は置かない。runtime は retained current `.kio` の下でのみ物理 view を導出する。root registration と Q_hard snapshot は task journal を byte-identical にコピーするため、移送で taskref を書換えない。`online:` / `offline:` / `embedding:` の typed placeholder は別契約のまま維持する。

これは物理ファイル名の portability 規約であり、object hash 算出・論理 identity の変更や
`kio_format_version` の MAJOR bump ではない ([03-data-model.md §2 / §8.1](03-data-model.md))。

## 5.1 EG2 のモデル・runtime 配置と取得

Embedding の接続設定がない端末では、モデルの準備後に通常の `kio index` と `kio search` が EG2 を使う。
`--offline` でも同じモデルを利用できる。準備状況は `kio model status` で確認する。


runtime library は LiteRT-LM v0.19.1 の C API 1.0.0 の共有 library（`liblitert-lm.so`・`liblitert-lm.dylib`・`litert-lm.dll`）を使い、
Kio release 所有の `lib/litert-lm/0.19.1/<target>/` に同梱し、配布 manifest の target ごとの SHA-256 と照合する。
取得元は公式 release の `litert_lm_c_api-1.0.0.zip`（SHA-256 `1d430d80eaf536f696a4922270ba55eb3d112189ac198c3066d487a45e3b4d4c`）で、
repo には binary を置かず、build のときに取得して照合する（D-20261120-01、D-20261120-02）。macOS arm64 / Windows x64 / Linux x64 の各配布物は library、
必要 export、依存関係と license/third-party NOTICE を固定し、検証済みとして配布する。
未検証の path/hash を推測せず、`.kio`、repo、current directory、PATH から native library を探索しない。
利用者による Python 導入、runtime download、自動 update は要求しない。

runtime は LiteRT-LM v0.19.1 の C API 1.0.0 に固定する。Kio CLI の build は
[固定 release の ZIP](https://github.com/google-ai-edge/LiteRT-LM/releases/download/v0.19.1/litert_lm_c_api-1.0.0.zip)
を取得し、123,469,788 バイトと SHA-256
`1d430d80eaf536f696a4922270ba55eb3d112189ac198c3066d487a45e3b4d4c`
を検証してから、対象 target の library と license を配置する。offline build では
`CARGO_NET_OFFLINE=true` と `KIO_LITERT_C_API_ZIP=<取得済み ZIP の絶対パス>` を渡す。配布物の `bin/kio` は
同じ配布ルートの `lib` を参照する。Cargo の開発 build は profile ディレクトリと同じ階層に
`lib` を配置する。通常の開発 build は Cargo 出力先の検証済み ZIP を再利用する。CI は job ごとに
ZIP を一度取得し、サイズと SHA-256 の照合後に各 build へ同じ入力を渡す。配布アーカイブの検証でも
target ごとの library SHA-256 を照合する。

モデルだけを明示取得または file import する。固定 artifact は次のとおり。

| 項目 | 値 |
| --- | --- |
| source | [litert-community/embeddinggemma-2-text-vision-440m-litert-lm](https://huggingface.co/litert-community/embeddinggemma-2-text-vision-440m-litert-lm) |
| revision | e301f74d5551b0c2641bd5cb4652a76239d5c5f8 |
| file | embeddinggemma-2-text-vision-440m.litertlm |
| bytes | 387,710,976 |
| SHA-256 | 92dcbea108899e5d6e30d919b0744f90d9967e80c67a4ab5503ac16d54f62eb0 |
| 固定取得先 | [revision 固定の model file](https://huggingface.co/litert-community/embeddinggemma-2-text-vision-440m-litert-lm/resolve/e301f74d5551b0c2641bd5cb4652a76239d5c5f8/embeddinggemma-2-text-vision-440m.litertlm) |
| license / 声明参照先 | [Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0)、[Google model card](https://ai.google.dev/gemma/docs/embeddinggemma/model_card_2)、[Gemma Prohibited Use Policy](https://ai.google.dev/gemma/prohibited_use_policy) |

確認内容と CLI は [06-cli-spec.md §1](06-cli-spec.md) を正本とする。
モデルは device-private data root の `models/embeddinggemma-2/<revision>/<sha>/` に置き、
`.kio` の共有・履歴・restore 対象にしない。cache は device cache 配下とする。
取得/import は temp で size/SHA-256 を検証してから atomic publish し、利用者の import 元を変更しない。
hash 不一致・disk 不足・中断は既存 valid model を保持し、ready と報告しない。
モデルは推論時、watch 起動時、build 時に暗黙取得せず、欠落は理由付き未準備とする。
取得確認は device 状態であり、scope の送信同意とは独立する。旧 store の migration や backfill は作らず、
current-format 検査と明示再 index の境界を維持する。

---

# 6. 検索バックエンド統一

MVP の標準全文検索バックエンドは SQLite FTS5 とする。Vector は sqlite-vec を標準とする。


> **リスク注記 (sqlite-vec)**: sqlite-vec は v0 系で API 未安定、ANN index を持たない全件 brute-force KNN である。M3-1 の性能目標 (20 scopes / 合計 10 万 chunk で p95 < 5 秒、[09-mvp-scope.md §4.1](09-mvp-scope.md)) は brute-force で達成可能な規模であり、text fallback ([05-runtime.md §1.1](05-runtime.md)) と合わせて現在の標準として維持する。

```text
MVP:
  MetadataStore = SQLite
  TextSearchBackend = SQLite FTS5
  VectorSearchBackend = sqlite-vec

```

---

# 7. Purge の保証範囲

`purge` は、Kio 管理下の object store (本文 bytes と派生 artifact — manifest object 含む)、index、pack、cache (`~/.cache/kio/open/` の一時展開を含む — [05-runtime.md §3.5](05-runtime.md))、
および Kio 自身のログ (`.kio/logs/access.jsonl`、`~/.local/share/kio/logs/` の
events / errors / metrics) から対象ファイル由来の情報を削除する操作である。
**snapshot DAG (commit / tree object) は書き換えない** — tree entry のメタデータ (path, raw_hash) は
履歴に残る (正本 [05-runtime.md §3.5](05-runtime.md))。
ログについては、**当該 scope の scope_id を持ち**対象の raw_hash / path / query を含む行の削除またはフィールドマスクを行う (device-global log の**別 scope の同一 raw_hash 行には触れない** — per-.kio dedup により同一 bytes が独立 scope に併存し得るため。scope 由来の行は scope_id を必須 field とする — §11.6)。
`redact_logs` デフォルト true (§11.6) の運用では query / path / prompt は元から記録されないため、
実務上のスクラブ対象は主に raw_hash 参照行に限られ軽量である。
purge 自体の実行記録 (`commit_type=purged`、tombstone) は監査可能性のため残す ([05-runtime.md §3.2](05-runtime.md))。

ただし、OS backup、Time Machine、クラウド同期の過去版、外部 export、ユーザーが手動コピーしたファイル、Kio 外のログまでは Kio 単体では保証しない。

UI 文言は、過剰な保証を避ける。

```text
推奨:
  Kio 管理下の本文と派生物を全履歴から削除 (ファイル名と存在の記録は履歴に残ります)

避ける:
  世界中のすべてのコピーを完全削除
```

`purge` は必ず次を要求する。

```text
影響範囲 preview
理由入力
明示確認
対象の削除 (raw / prepared / image / normalized / chunk / embedding — 共有派生は live 参照 0 のみ、
  SQLite 行 (chunks / chunk_config_generations / chunk_publications / chunk_vec / image_vec / embeddings / FTS) と、
  chunks.jsonl の**対象 chunk_id を参照する creation 行・publication event 行の全部**を含む。
  正本一覧は [05-runtime.md §3.5](05-runtime.md))
pack / cache / index rebuild
Kio 自身のログのスクラブ (該当行の削除またはマスク) と、その完了有無の結果表示
復元不能な最小 tombstone
```

---

# 7.5 `.kio` の整合性検証とバックアップ

「`.kio` 喪失は復旧不能」(§3 不変条件 3) である以上、破損の検出手段とバックアップ手順を
仕様として持つ。

## device 全体の修復 (`repair all` / `repair replica`)

`kio repair all` (`kio repair -a`) と `kio repair replica` (`kio repair -r`) は、CWD に依存せず
scope registry の `indexed=true` 全行を対象とする。検索参加を無効化した
`participates_in_global_search=false` の scope も、device 上に存在する indexed scope なので対象に含む。
registry は探索入力であり truth ではないため、各行は実際の `.kio/scope.json` と `scope_id` を照合する。
到達不能な行と identity / path が一致しない stale 行 (`KIO-E-REGISTRY-STALE-001`)、複数 live clone は
黙って無視せず `failed_scopes` に記録し、自動 prune / dedupe は行わない。registry 自体を開けない場合に
current scope だけへ縮退して「全体修復」と報告してはならない。例外として、selected scope の
`kio_format_version` 不一致は aggregate failure に変換せず、全 scope の version gate を device replica の
reset や scope 修復より先に完了し、`KIO-E-STORE-VERSION-001` / exit 8 で command 全体を停止する。

- **`repair replica` / `-r`**: 各 scope の `.kio/.lock` を個別に取得し、active purge journal が無いことを
  確認して、既存 `.kio/index/sqlite.db` から `aggregator.sqlite` へ完全射影する。source の HEAD / CAS /
  SQLite は変更しない。source SQLite が無い・破損している scope は失敗として残し、`repair all` を案内する。
- **`repair all` / `-a`**: 各 scope を `verify-objects` (prune 無し) → `rebuild-db` → replica 完全射影の順に
  修復する。raw object の working-tree からの回収と repaired commit は既存 fsck 規則どおり許可するが、
  `--prune-orphans` と `registry-prune` は確認を要する破壊操作なので含めない。device 全体を対象とする
  呼出しで予期せぬ外部通信や課金を起こさないため、新規 online send と既存 Batch job の provider poll /
  remote cleanup を禁止し、不足 enrichment は既存の offline task 規則に従う。

registry connection は対象一覧を owned snapshot として読み終えてから閉じ、その後に scope lock を
決定的順序で 1 個ずつ取得する (registry → scope の lock を同時保持しない)。exact-current version gate
通過後に発生した scope 固有 failure は残りを中断せず、全成功 0 / 部分成功 3 / 全失敗は
[06-cli-spec.md §7](06-cli-spec.md) の同一理由昇格・retryability 規則で返す。いずれも冪等であり、
2 回目は同じ正本から同じ完全状態へ収束する。

## 7.5.1 kio repair verify-objects (fsck 相当)

```bash
kio repair verify-objects
```

- `objects/` 配下の全 CAS object (raw / prepared / image / normalized_unit_object / chunk / embedding / manifest / toollock / tree / commit) を [03-data-model.md §8.1](03-data-model.md) の per-type algorithm で検証し (embedding は vector 長・有限値・vector digest も — 03 §8.1)、
  保存パス・参照 hash と照合する。chunk は object bytes の content hash ではなく semantic identity hash
  と fan-out key、さらに exact `text` / `text_hash` / normalized span を照合する
  ([03-data-model.md §8.1](03-data-model.md))。**embedding も chunk と同じく content hash ではなく identity hash と照合する**
  — 保存 key は「この vector が何の vector か」(target / profile / context) の hash であり、bytes の hash ではない。
  したがって「別の identity の下に置かれた object」は identity 再計算でしか検出できず、
  **vector 本体の bit flip は末尾の vector digest でしか検出できない** (保存 key は本体について何も言わない)
- path-named normalized working projection の unit bytes は content hash を持たないため hash 検証対象外とし、
  current loader が CAS から再生成できる cache とする。**manifest object
  (objects/manifests/ — [03-data-model.md §2.1](03-data-model.md)) は content-addressed であり再 hash 検証の対象**:
  各 tree entry の `normalize.manifest_hash` が実在する manifest object を指し、**かつ当該 manifest の
  (raw_hash, tool_profile_hash, gen) が entry 側と一致する**こと (hash が正しいだけの別 instance
  manifest への誤配線検出) (**tombstone / erase
  receipt が説明する purge 済み raw の entry を除く** — 下記 dead terminal 規則。purge は manifest object を
  削除するが tree は書き換えないため、この例外なしには正規 purge 直後の store が必ず corruption になる)、
  manifest の各 done entry が required non-null `unit_object_hash` を持ち、当該 `normalized_unit_object` CAS の
  JCS re-hash、full schema、unit_key / raw_hash / prepared_hash / tool_profile_hash / gen の manifest との一致を
  検査する。failed entry は explicit null でなければならず、field 欠落・done null・failed non-null は
  current-schema corruption として fail-closed にする。tree `manifest_hash` からこの closure を辿るため、
  `--at` / historical rebuild / Evidence Pointer は mutable projection を参照しない。HEAD tree の entry については
  作業コピー manifest.json の canonical JCS hash が一致することも検査する
  (不一致 = 破損ではなく「**未 finalize の進行状態**」として incomplete (exit 3) — manifest finalize と
  次回 snapshot の間のクラッシュ窓で正常に生じる。次回 index / batch resume が同期する。corruption と
  するのは manifest object 自体の再 hash 不一致のみ)
- canonical tag ref (`refs/tags-v1/tag-*`) と `names.jsonl` (論理名の truth —
  [03-data-model.md §2](03-data-model.md)) は**全行**を検査する: 各行の schema、`digest64` ↔
  `logical_name` の対応 (digest 再計算)、torn tail (最終の不完全行のみ切詰め — 途中の malformed 行は
  corruption)、各 canonical ref ↔ 最終有効行の対応 (03 §2 と同一規則)。対応行の無い canonical ref は
  corruption (ref の無い names 行は tag 削除後の残存として正常)
- SQLite index は検証対象外 (破損時は `rebuild-db` で再構築可能なため)。cursor replay の query vector は
  source SQLite に置かない device-local file cache であり、読取り時に digest を再検証する。欠落・破損の影響は
  cursor 拒否のみ ([04-pipeline.md §4.3](04-pipeline.md))

破損検出時の挙動:

```text
1. working tree に同一ファイルが現存し、再計算 raw_hash が一致
   → re-ingest で object を復元し、commit_type=repaired の commit を記録
     (復元した raw object は GC 対象外、05-runtime.md §2.6)
2. 復元手段なし
   → missing として errors.jsonl に KIO-E-STORE-CORRUPT-001 を記録し、
     (normalized unit の done `unit_object_hash` CAS 欠落も同様 — same-gen 再生成は行わない (unit object は
      immutable であり、非決定的な再生成は過去 commit の内容差し替えになる)。**現行 schema の
      store** の復元は backup restore、または明示の新 gen (`kio reindex --regenerate`) で行う。
      pre-contract development store はこの経路の入力ではなく、source から clean recreate する)
     影響を受ける commit hash の bounded 一覧と
     `external_pointers_may_be_affected=true` を表示する。Evidence Pointer は self-contained で
     registry がないため、存在しない pointer 一覧を推測・捏造しない
3. exit code: 破損 0 件 または 全件復元 = 0 / missing 残あり = 3
```

purge との整合: validated tombstone (lifecycle の event が purged / retired の**いずれでも** — retire は
event を削除せず監査を残すため説明能力を保つ) または erase receipt (non-public — 用途列挙は [08-evidence-pointer-spec.md §4.2](08-evidence-pointer-spec.md)) が説明する missing raw と
その derived (chunk・**当該 (raw_hash, tool_profile_hash) 配下の manifest object**) は正常な dead terminal として数え、
corruption にしない。**説明範囲の限定**: tombstone / erase receipt が説明できるのは、当該 purge event の
時点 (当該 purged / erased event の `in_commit`) **以前**の commit が参照する closure に限る — retire 後に再作成・再公開された
object の欠落は corruption とする (古い退役 event が新規破損を隠さない)。**tree 欠落**は
`.kio/gc/shallowed/<commit64>` receipt が説明する場合のみ正常
(shallow — [05-runtime.md §2.2](05-runtime.md))、receipt なき欠落は corruption。receipt-covered bytes は working copy から
自動復元しない。この receipt (= `.kio/gc/shallowed/` の shallow receipt) は public pointer API と re-ingest barrier には使わない (erase receipt の用途列挙は別 — [08-evidence-pointer-spec.md §4.2](08-evidence-pointer-spec.md))。validな`.kio/gc/in_progress`がある間、fsckはmarkerのfrozen commit/treeとreceipt/treeの遷移をstrict検証し、通常corruptionへ誤分類せず`gc_sweep_incomplete` (exit 3)を返す。malformed marker、frozen binding不一致、marker無しreceipt/tree共存はcorruptionであり、自動修復しない。purge journal が active
なら incomplete exit 3。marker 無し missing は ordinary store corruption、malformed / identity-conflicting
receipt も corruption とする。verified raw と marker の共存の正常判定・修復は **canonical final event ([08-evidence-pointer-spec.md §3.1](08-evidence-pointer-spec.md) 手順 5) を基準にする** (marker 単独の末尾では判定しない — 別 marker のより新しい purge を見逃す): 共存が**正常**なのは canonical final event が `retired` の場合
(resurrection — [05-runtime.md §3.5](05-runtime.md))。canonical final event が `erased` のまま verified raw が
存在する場合は raw を正とし、**その再 publication commit (canonical final event の `in_commit` を
ancestor に持つ ref 到達可能な commit) が存在するときに**、locked repair / 次の locked mutation で
`retired` event を append して整合させる。**canonical final event が `purged` (tombstone) なのに
verified raw が存在する場合**: canonical final purged event の `in_commit` を ancestor に持つ
ref 到達可能な再 publication commit が存在するなら、crash した resurrection の完遂として `retired` を
append して整合させる ([05-runtime.md §3.5](05-runtime.md) の補完規範と同一の因果条件)。**存在しなければ
incomplete purge として exit 3 で報告する** (retired を append しない —
purge 済み内容を fsck が復活させない。回復は同一対象への `kio purge --raw-hash` の再実行で冪等に
完遂できる — [05-runtime.md §3.5](05-runtime.md) の再 purge 規範。報告にはこの誘導を含める) (**receipt は除去しない** — 除去すると旧 commit が参照する
manifest 欠落を説明するものが消える。**commit がまだ無い場合 — snapshot finalize 前の crash — は
「未 finalize の進行状態」として incomplete (exit 3) とし、append しない** —
[05-runtime.md §3.5](05-runtime.md) の因果条件と同型)。

erase receipt の validation は schema_version で分岐する。**v2 (events[])**: strict schema / leaf
identity に加え、各 event が kind 別の必須 field を持つこと (**完全列挙**: purged = `at`・`in_commit`・
`reason`・`actor` / erased = `at`・`in_commit`・`actor` / retired = `at`・`in_commit`・`actor`・
`resurrection_commit`。**すべての current event で** `lifecycle_epoch` (lifecycle counter — 別系統) を必須とし、
purged / erased event では `epoch` (purge counter) も必須とする。**erased は `reason` (5 値 enum —
[02-philosophy.md §2.4](02-philosophy.md) の「どの正当事由で」を erase 後も保存する監査要件)** も必須。
reason は 5 値 enum であり、enum 外の値は corruption とする)、`erased` event の `in_commit` が bounded verified
CAS で ref-reachable な `commit_type=purged` commit を指すこと、当該 commit の `purged_raws` に対象
raw_hash が含まれること ([03-data-model.md §8](03-data-model.md) — `purged_raws` は store format の
初版から必須であり、欠落 commit は存在しない。欠落 = corruption)、各 `at` が canonical UTC でその event
の commit `created_at` と一致し invocation の fixed now より未来でないこと、event 列が有効な遷移
(erased を先頭に erased / retired が交互 — 末尾 event が現況) であること、terminal `retired` の
`resurrection_commit` が ref-reachable で、**直前の erased / purged event の `in_commit` を
ancestor に持つ (= 当該 purge より後の publication である)** ことを必須とする (**resurrection_commit の
verified tree が同一 raw_hash の leaf を含むことを tree 存置時に限り検証する** — auto 型 publication
commit は shallow 化で tree を失い得るため tree 不在時は本検証を省略する。defense-in-depth、
[08-evidence-pointer-spec.md](08-evidence-pointer-spec.md) 手順 8 と同型)。v1 flat (`erased_at` /
`purged_in_commit`) record は current lifecycle schema では受理せず corruption / incompatible format として fail-closed にする。reason 等を合成する conversion は置かない。**tombstone lifecycle にも同じ event 検証を適用する**
(kind 別必須 field・末尾 event 規則・torn / malformed = corruption に加え、**purged event の
`in_commit` が bounded verified CAS で ref-reachable な `commit_type=purged` commit を指すこと・
当該 commit の `purged_raws` への raw_hash membership・各 `at` の commit `created_at` 一致
(canonical UTC・invocation の fixed now より未来でないことも erased 側と同一)・
terminal `retired` の `resurrection_commit` 検証も erased 側と同一に必須**。遷移文法は marker 種別に従う — **tombstone は purged を先頭に purged / retired が交互**
(erased 開始の文法は receipt 専用)。検証失敗の marker は説明能力を持たず corruption とする —
偽 `in_commit` を持つ構造的に正しい tombstone が genuine missing を隠さない)。

**purge が説明する利用不能な履歴の報告**: 通常の `kio repair verify-objects` は、厳密な purge / lifecycle
検証で説明できる resurrection 前の missing normalized closure を、corruption と分離した expected
unavailable history として報告する。JSON の `purge_explained_missing_history_count` は、この分類に該当する
**古い reachable commit の normalize 参照ごと**に計数する (一意 object 数や欠落 unit 数ではない)。
他に実際の finding や incomplete 状態が無ければ `status="ok"` とするが、count > 0 なら
`external_pointers_may_be_affected=true` を維持する。`ok` は全履歴が復元可能という意味ではない。

この例外には、検証済み canonical purge / lifecycle evidence と、`manifest_hash` を含む exact old
`NormalizeRef` が必要である。cutoff は resurrection 時点ではなく、実際に検証した `purged` / `erased`
event の `in_commit` **以前 (当該 commit を含む)**。同じ exact closure が HEAD / current に現れる、または
purge 後の commit に現れる場合は、その closure に例外を適用しない。resurrection commit や新 generation の
欠落も保護しない。一方、古い commit が historical tag の root であることだけでは例外から除外しない。
manifest が存在する場合は全構造と残存する全 body を検証し、最初の missing unit で検査を打ち切って
別の corruption を隠してはならない。genuine missing、corrupt body / manifest、未検証・不正 marker は
引き続き finding とする。通常 verify / prune / replica / image authority はこの分類を共有する。
purge 後の re-ingest では有効な現在の closure から replica を再構築して再び検索可能にするが、
削除済みの古い closure は image ownership を与えない。prune 専用の検証省略で例外を実現しない。

**orphan 掃除 (`--prune-orphans`)**: `kio repair verify-objects --prune-orphans` は、どの manifest
からも参照されない orphan prepared / image (公開前 crash の残骸 — [05-runtime.md §3.5](05-runtime.md))、
および以下の staging 残骸を列挙し、確認プロンプト付きの locked repair として削除する。

- descriptor の無い staging root、または妥当な同一 scope の descriptor と path が不整合な root。
- terminal 化済み (done / failed permanent / abandoned / settled partial —
  [04-pipeline.md §5.2](04-pipeline.md)) task にのみ対応する staging root。
- 下記の特定不能退出経路を満たす root、および publication の所有下になく、全 scope blocker が
  無い abandoned normalized private directory (`.staged-<ULID>`)。

これは [07-adapter-spec.md §8.3](07-adapter-spec.md) の cleanup 失敗や crash 残骸を含む手動回収経路である。
「descriptor 無し / path 不整合」は安全性検査の免除ではない。malformed / foreign-scope descriptor、
hardlink、symlink / Windows reparse point、不正な namespace や読み取りエラーは fail-closed で計画を拒否する。

**拒否条件 (scope 全体で fail-closed)**: 当該 scope に以下のいずれかがあれば、他に削除可能な orphan が
あっても計画全体を拒否し、prune は一切実行しない (exit 3 / retryable)。

- state 0/1 の `batch_requests` 行。`request_kind` 不問で、`intent_token` が NULL の行も含む。
- non-terminal task: pending / running / paused / failed retryable、および再投入可能な failed unit が
  残る partial。全 unit terminal の settled partial は blocker ではない。
- active publication journal、pending atomic publication、active purge journal。
- normalized projection と immutable manifest / unit object の不一致など、未 finalize の publication 状態。

検証済みで公開済みの manifest に retryable failed unit があること**だけ**では、未 finalize publication と
みなさない。ただし対応する non-terminal task や in-flight request があれば上記で拒否する。
全 manifest の prepared / image 参照 (過去世代・公開済み retryable failed manifest を含む) を保護する。
private staged manifest の妥当な参照も今回の計画では live として保護するため、stage を削除した結果だけを
根拠に同じ計画へ CAS 削除を追加しない。残った orphan CAS の回収には次回の新しい計画が必要である。
拒否応答は blocker 種別・対象 (`intent_token`、NULL 時は request key、task / journal / path 等) と
次操作 (`kio batch resume` / `kio batch abandon` / journal 回復等) を示す。state 2/3 の request は blocker ではない。

**特定不能の退出経路** (task 記録の喪失許容 — [04-pipeline.md §1](04-pipeline.md)):
妥当で path と整合する descriptor の対応 task が見つからない root には、次の両経路を残す。
いずれも上記の全 scope blocker の不在と安全性検証が必要である。

1. descriptor の (raw_hash, tool_profile_hash) 配下に normalized instance が**少なくとも一つ存在**し、
   **存在する全 gen** の manifest の全 unit が terminal (done / failed permanent) であり、同 key の
   state 0/1 request が無いなら terminal 残骸とする。世代がゼロのとき、この条件を空集合で成立させない。
2. それ以外でも、lock 下で全 scope blocker の不在を検証し、ユーザーが明示確認した locked repair として
   削除できる。task 記録の喪失を永久 blocker にせず、cost-ledger や publication の検査を省略しない。

**確認から削除まで**: preview は保持した scope lock と実体に結び付いた opaque removal pin を持つ計画であり、
表示した pathname や hash の一覧そのものは削除権限ではない。apply は lock を保持したまま、全 blocker・現在の
live proof・現在も eligible として選択する全 pin を**最初の削除前に**再検査する。削除できるのは元の表示対象のうち現在も eligible な
同一実体だけで、新たな orphan を追加したり、同じ名前の置換物を採用したりしない。検査・削除エラーを握り潰さない。
複数対象の削除は一括 rollback を保証しない。途中失敗時には残存物とエラーを確認して再計画する。

**crash quarantine 回復**: `.kio-cas-remove-…` / `.kio-prune-directory-…` の名前だけを信頼して削除しない。
新しい preview で現在の scope / live proof / 実体を検証し、新たに確認した計画だけが残存 quarantine を回収できる。
canonical 名との共存、不正な名前、置換、その他安全性を証明できない状態は拒否する。

**現行の計画上限**: core `RemovalBudget` は計画全体で保持 handle / pin を 1,024、directory 深さを 32、
捕捉する物理 file size の合計を 1 GiB に制限する (対象件数 1,024 の意味ではなく、親・子の保持分も消費する)。
hash 検証では複数 pass で再読込するため、この値は累積 physical I/O の上限ではない。
live proof の walk は 1,000,000 entries、verification-byte budget は計上対象 byte の合計 1 GiB を上限とする。
後者は直接読む descriptor / projected manifest・unit / immutable manifest の byte と、正常に load した
unit / commit / tree の canonical-size 計上分を含む。shared CAS loader の hash / 再読込を含めた累積
physical I/O を 1 GiB に制限する保証ではない。個別 object / instance の既存上限、失敗時の読み取り上限、
検証 pass ごとの上限は別に適用し、shallow receipt helper も上限付きの 2 pass で検査する。
上限超過は `prune_limit` 等の明示的拒否とし、対象を黙って切り詰めたり、一部だけを承認済みにしたりしない。
大きな残骸集合の自動分割・無制限回収は提供しない。

**purge closure** は raw とその prepared / image / manifest / normalized_unit_object / chunk / embedding の
到達 object、および current projection / view cache を含む。purge / verify の marker による dead-terminal
説明も、この immutable unit-object closure に及ぶ。**purge 済み raw の open cache 残骸**: `--prune-orphans` は、当該 scope で canonical final event が
`purged` **または `erased`** である各 raw_hash について `~/.cache/kio/open/<raw_hash digest64>/` の
残存も検査し、存在すれば同じ locked repair の削除対象に含める ([06-cli-spec.md §1.1](06-cli-spec.md) の
cache publish と起動直前検査の間の crash は、publish 済み cache を除去主体なしに残し得る —
purge 完遂後の平文残存の回収経路。cache は再生成可能な非 truth であり、同一 raw が他 scope に
live で存在しても削除は安全 — 次回の open が再展開する)。**image cache も同様に回収する**:
orphan image の削除時は対応する `~/.cache/kio/open/image/<image_hash digest64>/`
([06-cli-spec.md §1.1](06-cli-spec.md)) を削除対象に含め、当該 scope のどの live manifest からも
参照されない image の cache dir 残存も同じ検査で回収する (crash 窓の残存は raw と同型。**判定は
当該 scope の manifest 列挙による** — 他 scope で live な同一 image の cache を削除し得るが、
cache は再生成可能な非 truth であり次回の open が再 materialize する = raw と同じ削除安全性)。

MVP では手動実行のみとする。

### Read-only unreachable-object inventory との責務分離

Phase 4 milestone 8 の `kio gc --dry-run --prune-unreachable` は `verify-objects` のrepair計画でも、
`--prune-orphans` のpreviewでもない。前者は全physical CAS objectをdescriptor-boundで2回読み、
正本graphから診断分類を返すだけで、lock leaf・scope・cacheを含め一切書き換えない。後者だけが
確認付きlocked repairとしてprepared/image/staging/open-cache lifecycleを削除できる。

したがって inventory の `candidate` 行を `prune_orphans_apply` へ渡すAPI、report再読込み、receipt、
resume state、削除executorは置かない。prepared/imageはinventoryでは常に`inventory_only`であり、
manifest/normalized-unit/embedding/未公開tool-lockのdiagnostic candidateも現行operationでは削除不能である。
分類とschemaの正本は [05-runtime.md §2.7](05-runtime.md) / [06-cli-spec.md §6.2](06-cli-spec.md)。

## 7.5.2 バックアップ運用

Batch recovery の専用鍵は `$XDG_DATA_HOME/kio/batch-recovery-key` の private 32 bytes であり、
`cursor-key` と共用しない。central ledger とこの鍵を同じ運用時点で private（保管時は暗号化）backup する。
既存の `kio ledger backup` artifact に鍵は同梱されないため、鍵は別途 protected backup として保持する。
`.kio` backup、tool profile、send grant、通常 JSON 出力へ鍵または recovery HMAC をコピーしない。
credential rotation 前に pending job と terminal cleanup を drain する。鍵が欠落し、versioned recovery scope を
持つ未解決行がある場合は自動再生成せず停止する。元の authorized credential / private key を復元するか、
明示 `kio batch abandon` で未解決行を扱う。残骸 cleanup が未確認の行は引き続き保持されるため、
abandon 自体を鍵再生成の許可とみなさない。旧 constant scope と新 scope は自動 rebind しない。

知識の `.kio` backup と、
device/central operational truth の backup は別物であり、後者を `.kio` restore で初期化・上書きしてはならない。

知識の `.kio` backup は次のコピー手順に従う。device-global ledger はこのコピーの
対象ではなく、後述の専用 CLI artifact 契約に従う。

```text
1. .kio ディレクトリごとのコピー (MVP の推奨手段)
   - コピー中に kio が書き込まないこと (.kio/.lock 未取得状態) を確認してから行う。
     **注意: この確認は check-then-act であり、確認とコピーの間の書き込みまでは防げない** —
     コピー中に kio コマンドを実行しないことがユーザー前提。厳密な原子性が必要なら
     filesystem スナップショット (APFS/btrfs 等) 上でコピーする。復元後は
     `kio repair verify-objects` (§7.5.1) を必ず実行して整合を確認する
   - sqlite.db は repair rebuild-db で完全に再構築可能である。cursor replay の query-vector cache は `.kio` 外の device-local file であり、バックアップ対象ではない（喪失時は cursor を拒否し再検索する [04-pipeline.md §4.3](04-pipeline.md)）。ただし**最低保全集合は objects/ と refs/ では
     なく、[03-data-model.md §4.1](03-data-model.md) の truth 区分の全行** (scope.json / config /
     tool-lock / tombstones + erase receipts / chunks.jsonl / access.jsonl を含む) — これらは
     いずれも喪失時復旧不能である
   - **デバイスグローバル ledger は `.kio` コピーに含まれない**。`cost-ledger.sqlite` 単体の
     コピーは authority/checkpoint と private lifecycle binding を欠くため復元 recipe ではない。

```

### デバイス課金台帳のライフサイクル

`kio ledger init` は central ledger を明示的に作成する。モデルの取得・import、scope 初期化、
offline indexing、全文検索は台帳を初期化しない。モデル準備は台帳を照会・修復しない。
初期化前の支出は不明であり、有料処理を新規に許可する根拠にはできない。
無料実行と予算観測の扱いは [04 の予算契約](04-pipeline.md#54-cost-guardrail--kill-switch) に従う。

台帳の正本は `cost-ledger.sqlite` と、その ledger ID・era に結び付いた private authority と checkpoint である。
台帳の保護は、存在する場合の SQLite WAL 調整ファイル、`cost-ledger.sqlite.authority.json`、
`cost-ledger.sqlite.checkpoint.json`、private backup proof、恒久の `ledger.lifecycle.lock` にも適用する。
checkpoint は単調増加する 64-bit 符号付きの sequence で書き込み世代を特定する。
通常操作と provider 照合は欠けた checkpoint の作成、schema 修復、sequence の巻戻し、
別 era の採用を行わない。初期化の中断は `ledger init --resume` で、同じ pending identity と
空の課金履歴が検証できる場合だけ再開する。初期化の pending record は DB より前に耐久化し、
既存の完全・部分 artifact は `ledger init` で置き換えない。

台帳の各書込みは、実際に使う SQLite 接続の検証、transaction、次の checkpoint の耐久公開から
COMMIT まで端末の lifecycle lock を保持する。checkpoint は COMMIT より先に公開し、間の中断で
不一致が生じたら後続の有料処理を止める。古い backup を会計の基準にできない。
保持済み directory/file handle と no-follow 検査で危険な差替えを拒否し、保護は §4.3 に従う。

`ledger status` は private snapshot を用い、元の SQLite を書込み用に開かない。
snapshot と backup は同じ lifecycle lock と identity の検証の下で、bounded streaming または SQLite
online backup で扱う。旧来の固定 database/copy byte 上限だけでは拒否しない。完全な DB と WAL 整合性、
authority、checkpoint を検証してから結果を利用・公開する。
`ledger backup --to <absolute-directory>` は世代を固定する private proof を記録し、owner-private の
成果物を create-only で公開する。元の bytes と権限は変更せず、不完全な backup を完成品として公開しない。
資源不足と破損を区別し、いずれの場合も台帳不明のまま有料処理を送信しない。

`ledger restore --from <absolute-directory>` の対象は欠損した database に限る。restore journal または DB
の公開前に、既存の private authority・checkpoint・backup proof が同一の ledger ID、era、sequence、
正確な SQLite image を指すことを照合する。既存 DB、pending write、古い世代、変更された artifact、
欠けた証明は拒否する。台帳 backup/restore で scope の知識、承認、device trust は復元しない。

後続の有料処理は、lifecycle lock 内で中断した書込みの整合性を検証し、証明できれば自動回復する。
証拠が不足・不一致の場合は有料処理を止め、[ledger recover](06-cli-spec.md#device-global-ledger-recovery)
による明示検査・回復を案内する。provider 側の
job 一覧が取得できても、失われた、または照会できない依頼の費用を確定したことにはならない。
課金状態を確認できる証拠がそろうまで、不明状態を表示して新規の有料処理を止める。

知識の backup を戻した後は `kio repair verify-objects` で整合性を確認する。外部ドライブ・クラウド
ストレージの placeholder file 上の `.kio` は破損リスクが高いため、§4 の境界方針の確定
までは推奨しない。

## 7.5.3 SQLite schema 変更の規約 (rebuild vs in-place migration)

sqlite.db / scope-registry.sqlite / aggregator.sqlite は正本から再構築可能な cache である ([03-data-model.md §4.1](03-data-model.md))。cursor replay の query-vector cache は device-local file であり、SQLite schema migration の対象ではない ([04-pipeline.md §4.3](04-pipeline.md))。
したがって schema 変更のデフォルト経路は **migration を書かず再構築する** こと
(sqlite.db は `kio repair rebuild-db`、registry は各 `.kio` の rescan、aggregator は writer / repair の完全射影)。

**`cost-ledger.sqlite` はこのデフォルトの対象外** — 課金記録と in-flight Batch intent の再構築不可な
運用上の truth である ([04-pipeline.md §5.4](04-pipeline.md))。そのため旧 JSONL importer、`.migrated`
rename、**JSONL cutover 用** marker、列 default/backfill を用いる後方互換 migration は置かない。current
`schema_migrations` の historical restore marker は拒否 artifact として読むだけで、通常操作が clear / repair する経路は持たない。

台帳を利用する操作でのみ ([操作別前提条件](#113-設定ファイル-schema-validation))、
`cost_ledger` / `batch_requests` / `schema_migrations` / `ledger_metadata` の **4 表すべて**の table 定義、および
`idx_cost_ledger_month` / `idx_batch_requests_inflight` を canonical DDL と比較する。明示 init で完全に空の artifact set
だけを current schema で初期化できる。既存 ledger が不一致・欠損・読取不能なら、**bytes を保存した
まま一切 rename / ALTER / DROP / import せず、その台帳依存操作を fail-closed** にする。
無料 local 処理は台帳を前提にせず、read-only 予算観測の取得不能は
[04 §5.4](04-pipeline.md#54-cost-guardrail--kill-switch) の unknown 表示に従う。
エラーは ledger が non-rebuildable
であることと、明示的な operator recovery が必要なことを示す。推測変換や startup の自動修復で課金額・
intent・監査履歴を失わせてはならない。current-schema ledger の torn write / provider crash recovery は
§5.4 / §5.8 の既存の recovery 契約として維持するが、旧 shape を current shape と見なす契約ではない。

`PRAGMA user_version` は互換 reader のために導入しない。derived SQLite cache は schema fingerprint が
current と一致しない既存 DB を無変更で `kio repair rebuild-db` へ誘導し、fresh / missing DB だけを
current schema で作成する。この gate は最初の書込みより前に評価する。

---

# 8. commit_type の固定 enum について

この節の固定値は現行 RC format の契約である。安定版前の製品設計で旧形式を明示的に廃止する場合は
[11-product-requirements.md](11-product-requirements.md) の破壊的変更方針を優先する。
復元 provenance を持つ新形式の提案は [13-linear-history.md](13-linear-history.md) を参照する。

現在の正本では、`commit_type` を `manual / auto / repaired / purged` の4種に閉じる。`migrated` を含む store は current reader の受理対象ではない。

この方針を採用する場合でも、実装では以下を守る。

```text
type に混ぜない情報は actor / source / trigger / metadata に逃がす
metadata には schema_version を持たせる
未知 type を読んだ場合の error message を明確にする
新 type が必要に見える場合は、まず既存 type + metadata で表現できないか確認する
```

current reader は [05-runtime.md §2](05-runtime.md) の値域だけを受理し、legacy enum の読取りや変換を行わない。

---

# 9. Adapter セキュリティ

### 実装者向け: device-private file の Unix import

継承した Unix FD は `/dev/fd/N` を owner-private な 0700 root として一度だけ import する。以後の suffix は
その retained root から NOFOLLOW で開き、diagnostic path は再 open しない。Linux の SQLite はその FD を複製して得た owned FD で
開く。これは device authority、grant、trust、ledger の内部境界であり、通常の利用者 CLI path の意味や
引数を変更しない。

R23 の Markdownize / Embedding Adapter は Kio 同梱の built-in target のみを実行し、
任意コマンドや任意 URL への差し替えは受理しない。

最低限必要な制御:

```text
allow_network
allowed_scope
max_input_bytes
timeout_seconds
redact_logs
store_request_body = false
store_response_body = false
secret redaction
```

これらの policy の強制モデル (宣言 + 監査であって sandbox 保証ではないこと) は
[07-adapter-spec.md §7.1](07-adapter-spec.md) を正本とする。

オンライン Adapter は、明示 opt-in なしにファイル内容を送信してはならない。opt-in の
単位（外部宛先／loopback の区別）・寿命・revoke は [07-adapter-spec.md §3](07-adapter-spec.md) を
正本とする。初回スキャン preview でも、network transmission policy を表示する。

---

Office renderer の対応 Linux desktop 条件、不足する機構の診断と代替抽出経路は
[07 §5.1](07-adapter-spec.md#51-prepare) を正本とする。隔離不能を未導入と表示せず、
既存のローカル検索・抽出まで停止しない。

Linux・macOS で隔離を構成できない場合に Office 変換を許すには、端末の
`$XDG_CONFIG_HOME/kio/config.toml`（未設定時は `$HOME/.config/kio/config.toml`）に次を設定する。

```toml
[office]
allow_unisolated_conversion = true
```

隔離なしで起動すると警告が表示される。このとき renderer は OS ユーザーの権限でファイルやネットワークにアクセスできる。

## 9.1 Incremental Markdownize (要件)

ファイルが更新された場合、Markdownize (OCR を含む) Adapter には **新 raw だけでなく、旧 raw + 旧 normalized Markdown + 変更ヒント** をセットで渡し、変更が軽微なら Adapter が部分更新を返す方式を採用する。MVP〜v1 のプロダクト要件として確定する。

目的:

```text
1. LLM API コスト抑制 (04-pipeline.md §5.4 の cost guardrail と整合)
2. 全文再生成による表記ゆれ・見出し変動を抑制
   → unit_key / chunk / Evidence Pointer の安定性向上
3. 変わっていない unit の再 Markdownize 呼び出しを完全排除
   (embedding は text_hash 一致による再利用で抑制する, 04-pipeline.md §5.5)
```

実装責務の分担:

```text
Kio:
  - 変更検出 (raw_hash 変化 + unit_mapping による変化率算出, 04-pipeline.md §2.2)
  - 発動条件の判定 (capability / 閾値 / 連続回数)
  - Adapter への入力組み立て (旧 raw, 旧 Markdown, hints)
  - 送信前に確定した fallback_to_full の Full 選択。同期有料 incremental の送信後は自動 Full 再送せず、
    result_unknown と明示再送承認の規則に従う
  - normalization_run への mode/parent_run_id/changed_unit_keys の記録

Markdownize Adapter:
  - capabilities = ["incremental_update"] の宣言
  - incremental 入力を受け取って updated_units / unchanged_unit_keys を返す
  - 軽微でないと判断したら fallback_to_full=true を返す
```

Adapter が `incremental_update` capability を宣言しない場合は、Kio は常に full モードで Adapter を呼ぶ。これは current capability contract の縮退であり、旧 store / object reader の後方互換ではない。

詳細仕様: [04-pipeline.md §2, §3](04-pipeline.md), [07-adapter-spec.md §8](07-adapter-spec.md)

### 同期結果不明の回復

同期 OCR / document embedding が `result_unknown` で terminal になった場合、通常の `batch resume`、
`batch retry`、`reindex` は送信を再開しない。operator は `kio status` が表示する 4 組 task key を確認して、
次を明示実行する。

```text
kio batch retry --resend-unknown <scope/adapter/input_hash/tool_profile_hash> --yes
kio batch resume --online
```

前者は監査を記録して、その current policy / profile / 入力でなお送信可能な対象だけに一度の新しい相 1 を
許可する。provider 送信はしない。後者が current policy、Adapter grant、secret grant、予算を再検査して
fresh reservation で初めて送信する。OCR の送信は Full を選ぶが、partial task では既に失敗した unit subset
だけを対象にし、既存の immutable done unit を置換しない。以前の `unknown_settled` 課金は保持する。embedding では明示した入力の content group を単位とする。

これは既知 Batch job の結果再収集とは別である。Batch job / output が既知でローカル保存だけが失敗した場合は
`kio batch resume --online` で同じ output を再収集し、新しい job・予約・`--resend-unknown` 承認は作らない。Mistral OCR の sync と Batch は同じ画像・応答の
受入条件に従う。既知 Batch 結果の画像 CAS 保存に失敗した場合は、provider 応答の拒否と区別して
`KIO-E-BATCH-RESULT-STORE-001` を返し、job と予約を保つ。

同期 OCR は結果の事後照会ができない。送信中断、送信後の transport・応答契約・結果公開の
失敗、送信済み incremental OCR の `fallback_to_full` は、予約を保守的に一度精算し
`result_unknown` とする。認証・rate limit・quota の明示的な拒否で未課金と確定した場合は、
新しい予約で通常の回復ができる。自動で Full を選べるのは incremental の不適用が送信前に
確定した場合に限る。document embedding の同期応答が不明な場合も、結果不明の精算を行う。

設定上書き例 (`.kio/config.toml`):

```toml
[markdownize.incremental]
enabled = true
threshold = 0.30
max_consecutive = 5
```

---

# 10. 現行仕様の索引

以下の仕様は既に正本 spec に統合済みである。

```text
object store / snapshot DAG      → 03-data-model.md
Evidence Pointer schema          → 08-evidence-pointer-spec.md
永続ストア一覧 (SQLite/file 境界) → 03-data-model.md §4.1
SQLite schema (index / registry) → 04-pipeline.md §4 / 10-operations.md §3
object / manifest schema         → 03-data-model.md §8
ingest / markdownize / snapshot  → 04-pipeline.md
export / resume-retry           → 05-runtime.md / 04-pipeline.md §5.7
検索評価規約 / 評価指標定義        → 09-mvp-scope.md §4.3
done criteria                    → 09-mvp-scope.md
```

---

# 11. 横断規約 (cross-cutting contracts)

複数のドキュメントで部分的に触れられている規約事項を一元化する。各個別ドキュメントの記述はこの章を **正本** として参照する。

## 11.1 エラーコード namespace

すべての error は `KIO-E-<DOMAIN>-<SUBDOMAIN>-<NNN>` 形式の **error_code** を持つ。`error_kind` などのフリーテキストはユーザー向け表示専用で、機械判定には `error_code` を使う (明示例外 = manifest `units[]` / Adapter 出力 `failed_units` の `error_kind` — [04-pipeline.md §5.3](04-pipeline.md) の閉 enum であり、unit 単位の retry 可否判定に使う)。

DOMAIN の扱い、code の一覧の正本、spec へ記載する code の範囲は [06-cli-spec.md §8](06-cli-spec.md) に従う。

## 11.2 CLI exit code

exit code の一覧と割当規則の正本は [06-cli-spec.md §7](06-cli-spec.md) である。

## 11.3 設定ファイル schema validation

JSON Schema は本体に同梱し、TOML は JSON 等価表現として検証する。
操作が利用する設定・権限だけを検証する。ローカルの status、全文検索、init、export、restore、index は、
未使用の Adapter 設定や managed CA の欠落・未承認・不正・安全性の不備だけでは停止しない。
選択済みの依存が利用できない場合は、その操作で理由を報告する。設定を自動修復せず、
別の設定済み宛先には切り替えない。Adapter の readiness と理由はローカルの処理結果と区別して表示する。
credential を使う前にその保護を確認する。managed CA の取得・検証は選択した HTTPS 送信に限り、
[ローカル窓の送信境界](07-adapter-spec.md#31-ローカル窓の送信境界) の dispatch までの lock 保持に従う。
ローカル policy、内容の整合性、コード実行の安全性に必要な前提は各操作で引き続き検証する。

全文検索と原本 export は作業用 `.kio/tool-lock.json` に依存しない。ベクトル検索は検索レプリカに記録した
ベクトル profile と選択した Adapter profile を照合する。原本 export は履歴オブジェクトの hash を検証し、
evidence 指定では履歴に記録された派生物の profile と世代も照合する。
`batch resume` / `batch retry` は処理する永続タスクが来歴の公開またはベクトル空間の選択に関わる場合に
作業用 lock を検証する。必要な lock が欠落した場合は、対象 scope での `kio index` による再生成を案内する。
台帳の行を直接選択する操作は、選択した行とタスクに適用される照合を行う。

```text
~/.config/kio/tools.toml          → schemas/tools.schema.json
~/.config/kio/config.toml         → schemas/user-config.schema.json
.kio/config.toml                  → schemas/folder-config.schema.json
.kio/scope.json                   → schemas/scope.schema.json
.kio/tool-lock.json               → schemas/tool-lock.schema.json
.kio/manifest.json (簡易管理時)    → schemas/manifest.schema.json
```

validation 失敗は exit code 2 で停止し、`KIO-E-CONFIG-SCHEMA-001` を返す。schema は semver で版管理する。format change は新しい current version を選択するが、migration / old-version read-only / dual-read を定義しない (§11.5)。

`scope.schema.json` は少なくとも次の key を定義する: `scope_id` (required)・子 `.kio` リンク ([03-data-model.md §2](03-data-model.md))・`scan_approval` (optional — §1 の取り込み承認記録。required field は §1 の記録一覧と一致)・`approvals[]` (optional — 外部宛先の adapter 単位 network opt-in（loopback の通常承認は 07 §3.1 の device record）。要素の required field = scope_id / tool_id / execution_mode / tool_profile_hash / approved_at / approval_method / status (`active` | `revoked`)、status=revoked の行は revoked_at も必須 — [07-adapter-spec.md §3](07-adapter-spec.md))・`approval_pending` (optional — 外部宛先の中断した明示承認の監査・診断記録。単一 object で、存在する場合の required field = scope_id / tool_id / execution_mode / tool_profile_hash / approved_at / approval_method。pending は active 行を作らず、自動 publish・cleanup・監査値補完の対象にしない。次の送信には fresh な明示承認が必要)・`approvals_initialized` (optional boolean — 承認 lifecycle の監査状態。行の有効化、初回例外、または自動 materialize の根拠にはしない)。これらの更新は retained store lock と束縛済み metadata handle による serialized compare/write で行う。atomic rename は検証済み bytes の publication 手段であって CAS ではない。**`approval_pending` key 全体の不在は valid で pending intent 無しを表す。一方、存在する pending の required field 欠落・型不正は schema error / fail-closed** である。`approvals[]` が存在する場合の各行も同じく strict に検証し、`status` 欠落行は送信を許可しない (既定値で active と読む経路は持たない)。**未知 key は schema error** (fail-closed)。この schema validation は `kio_format_version == KIO_FORMAT_VERSION` の完全一致判定より後に走る。missing / non-string / malformed / older / newer / unknown を含む non-current store は schema validation へ進めず `KIO-E-STORE-VERSION-001` / exit 8 で全 command が拒否する。`approvals[]`・`approval_pending`・`approvals_initialized` の**全て**を欠く current-version scope.json は valid であり、欠落 = 当該承認なしとして扱う。

`folder-config.schema.json` は `[chunking].unicode_version` を **required** とする (省略不可・default なし — `kio init` が実装同梱の UCD 版 (現在の既定 = 17.0.0) を明示記録する、[03-data-model.md §5.3](03-data-model.md) / [06-cli-spec.md §1](06-cli-spec.md))。これを欠く `.kio/config.toml` は schema error (exit 2) とする — required field に既定値の代替経路は持たない。`[markdownize].bbox_annotation` (boolean、既定 true — [07-adapter-spec.md §5.2](07-adapter-spec.md)、値は tool_profile_hash に畳み込む) も本 schema の正式 key として定義する。

`tools.schema.json` は adapter ごとの `pricing` を定義する: **key = billable_units の kind 閉 enum (pages | tokens_in | image_tokens_in | tokens_out — [07-adapter-spec.md §4](07-adapter-spec.md))、値 = 有限・非負の USD 単価 (REAL)、未知 key は schema error**。**billable を宣言する Adapter ([07-adapter-spec.md §5.5](07-adapter-spec.md) 条件 6) は、AdapterProfile の `billable_kinds` (報告し得る kind の閉集合の宣言 — [07-adapter-spec.md §4](07-adapter-spec.md)) の全 kind が `pricing` に被覆されること (pricing keys ⊇ billable_kinds) を送信前に検査する (欠落は config error — fail-closed)**。billable 宣言 Adapter の profile required には `reject_billing` (閉 enum — [07-adapter-spec.md §4](07-adapter-spec.md)) も含める (**AdapterProfile の実行時受入規範であり、tools.schema.json の検証対象ではない** — 欠落は 07 §4 のとおり fail-closed "billable" として読む)。終端時に初めて解決不能と判明した場合の縮退は [04-pipeline.md §5.4](04-pipeline.md)。

embedding の `embedding_semantics` と image receipt の型付き入力は
[03-data-model.md §5.1 / §8.1](03-data-model.md)、`external_send` の閉 enum は同 §11 に従い、
profile hash の canonical whitelist と対応 schema に明示的に含める。未知 JSON field の黙認で代用しない。
汎用 local endpoint の model/wire/capability は [07-adapter-spec.md §5.3](07-adapter-spec.md) に従う。

`user-config.schema.json` は device cap (`[budget]`、[04-pipeline.md §5.4](04-pipeline.md)) を含む。**log 保持の正規 key = `[observability] retention_days`** (整数 1〜3650・既定 30 — §11.6 の「config 上書き可」の実体。device logs (events / metrics / errors) と scope-local `.kio/logs/access.jsonl` の双方に適用する)。

## 11.4 時刻・タイムゾーン

すべての永続データ (commit timestamps, normalization_runs, access_events, snapshot lineage 等) の時刻は **UTC ISO8601 拡張形式 + suffix `Z`** に固定する。**例外 = SQLite ストアの内部時刻列** (cost-ledger.sqlite の recorded_at / job_create_started_at / stale_after_at / completed_at / created_at — [04-pipeline.md §5.4](04-pipeline.md)): SQL での比較・期限演算のため **UTC epoch ミリ秒の INTEGER** を正とする (JSON / JSONL / UI 境界へ出す際に ISO8601+Z へ変換する)。**暦の演算も UTC で行う** — `cost_ledger.month` ('YYYY-MM') は `recorded_at` の UTC 暦月から導出し、[04-pipeline.md §5.4](04-pipeline.md) の剪定の「前月以前」判定も UTC 暦月の月初 epoch ms を境界とする (local TZ は UI 表示限定 — 下記)。

```text
正:   2026-04-25T12:00:00Z
正:   2026-04-25T12:00:00.123456Z
誤:   2026-04-25T12:00:00      (TZ 欠落)
誤:   2026-04-25T12:00:00+09:00 (local 表記)
```

ユーザー向け UI 表示時のみ local TZ に変換する。snapshot lineage の順序判定は UTC タイムスタンプを使い、Lamport/HLC 系の論理時計は v0 では採用しない (採用判断は v2 の同期設計で別途。経緯: 旧 research/synchronization.md — git 履歴)。

## 11.5 current-format boundary

現在の保存形式は `KIO_FORMAT_VERSION = "3.0.0"` である。製品や配布物の version とは独立する。
tag 名の identity は [データモデル](03-data-model.md#2-kio-物理レイアウト) に従う。

current reader は `KIO_FORMAT_VERSION` と**完全一致**する string の `kio_format_version` だけを受理する。この判定は、すべての incompatible store に安定した `KIO-E-STORE-VERSION-001` / exit 8 を返すためだけに current schema validation より先に行う。missing、non-string、malformed、older、newer、unknown を含む任意の non-current 値は拒否し、いかなる command も拒否前に store bytes を変更してはならない。

この境界は reader / search / repair / historical の全 command に適用する。migration reader、old-version reader、read-only compatibility mode、best-effort 例外はない。multi-scope search は selected scope が non-current と分かった時点で停止し、その scope を `excluded_scopes` に記録せず、version fallback を記録せず、healthy scope だけの partial result を返さない。incompatible derived SQLite も byte-for-byte で残し、`repair rebuild-db` は validated current commit/tree/manifest/CAS truth からだけ再構築し、old row を読まない。

`.kio/.store-gate` は全 OS の init で作る必須の空 regular file である。内容と identity は不変で、通常操作による作成・削除・置換や repair による補完は認めない。current store で欠落・非 regular・非空なら fail-closed にする。gate が欠落している旧形式でも version 判定を先に行い、`KIO-E-STORE-VERSION-001` / exit 8 を返す。旧形式へ gate を追加する migration や旧形式を読み書きする互換経路は置かない。

current-format の recovery は別契約である。fresh / missing derived SQLite は current schema で初期化してよく、torn write や current-format lifecycle / purge の失敗には定められた fail-closed recovery を維持する。`cost-ledger.sqlite` は non-rebuildable truth であり、old / missing / incompatible shape は import、rename、ALTER、推測変換をせず保存して拒否する。canonical digest-only name、Unicode NFC/case folding、Windows write/read/hash verification の portability も維持するが、legacy physical-name fallback は維持しない。

format change が新しい `KIO_FORMAT_VERSION` を選択した時点で、旧 version は直ちに non-current となる。semver / CHANGELOG は変更を記録するが、migration、dual-read、read-only compatibility を認可しない。独立して version を持つ他の interface はそれぞれの validation 規約に従う。

tree と commit の必須 field は [03 の object schema](03-data-model.md#tree--commit-object) に従う。

**Adapter 入出力の `spec_version` bump 規約**: `tool-lock.json` の `spec_version` および Adapter 入出力 schema ([04-pipeline.md §3.1](04-pipeline.md)) の `spec_version` は単調増加の整数とする。bump するのは、フィールドの削除・必須化・意味変更など**旧 Adapter が誤動作しうる変更のみ** (MAJOR 相当。該当 spec と CHANGELOG への明示記載必須)。optional フィールドの追加では bump せず、代わりに Adapter は未知フィールドを無視しなければならない (MUST ignore unknown fields)。不一致時の挙動は分業する: Adapter 側は `invalid_input` として失敗する ([07-adapter-spec.md §8.1](07-adapter-spec.md))。**full fallback が有効なのは incremental capability だけが非互換な場合に限る** — spec_version 自体の非互換は full で呼び直しても同じ拒否を再生するため、当該 online Adapter のタスクを failed permanent (Adapter 更新が必要) とし、同梱 deterministic Adapter のベースラインは影響なく継続する ([07-adapter-spec.md §8.1](07-adapter-spec.md) と同旨)。index 全体の停止を引き起こさないという保証は、このベースライン継続が担う。

current `commit_type` の値域は [05-runtime.md §2](05-runtime.md) を正本とする。

## 11.6 観測 (observability)

`logs/access.jsonl` 以外に、以下の構造化ログを `~/.local/share/kio/logs/` に出す。

```text
events.jsonl       重要イベント (commit, gc, purge, schema migration)
metrics.jsonl      数値メトリクス (任意の interval、デフォルト1時間に1行)
errors.jsonl       error_code 付きの全エラー
```

各行 JSON で次のフィールドを必須とする:

```text
ts        UTC ISO8601 (§11.4)
level     debug | info | warn | error
code      error_code (KIO-E-) / event_code (KIO-EV-) / metric_code (KIO-M- — [05-runtime.md §7](05-runtime.md))
component batch | search | commit | gc | ...
message   人間可読な短文 (非機微テンプレートに限る — query / path / prompt 等の値は context 側に
          置いて redaction を通す。自由文へ機微値を埋め込まない)
context   必須 field (空 object 可) — 値は JSON object (tool_profile_hash, commit_hash, raw_hash,
          scope_id 等。file_id は廃止済み識別子のため使わない。
          **scope 由来の行は context.scope_id を必須とする** — purge の対象化キー (§7)。
          複数 scope に跨る行 (横断検索 metric 等) は scope_id を持たない — **そのためこれらの行には
          raw_hash / path / query 等の対象由来値を記録しない** (purge の対象化が届かないため。
          必要なら行を scope 別に分割する))
```

ログのローテーションは日次、保持は 30 日 (config 上書き可 — 正規 key = `[observability] retention_days`、§11.3)。**scope-local の
`.kio/logs/access.jsonl` も同じ規範の対象とする** (日次 rotation + 保持日数は同 config・既定 30 日 —
無操作でも検索対象であり続ける scope の unbounded 成長を防ぐ。purge の scrub は**全保持世代**に
適用する — rotation は scrub の対象範囲を狭めない。access_events の正本性は保持期間内の記録に
ついて成立し、期間経過後の世代破棄は監査要件に応じ config で延長して調整する)。`redact_logs` の
デフォルトは **true** であり、`[adapter.policy]` に限らず observability ログ
(events / metrics / errors) と access.jsonl の全域に適用される。true の場合、
`context` の `query`, `path`, `prompt` 等の機微フィールドを、nested な値も含めて同一 policy でマスクする (`message` は上記のとおり非機微テンプレート限定 — マスク対象の値を含めない)。
false への変更は明示設定のみで行える。

## 11.7 推奨 Reading Path

Reading Path の正本は [README.md §1](README.md)。docs/ 直下のファイル名の数字プレフィックスがそのまま読む順番であり、本書で別の順序を定義しない。

正式受入の候補、workflow、受領書の契約は [v1 正式受入](../tasks/v1-acceptance.md) を参照する。GPU ホストの固定入力または配置 helper が変わった場合の再配置は、[GPU ホストの運用手順](../scripts/v1-local-gpu/README.md#candidate-bound-deployment-proposal) に従う。

---

# 12. RC draft artifact の検証と導入

本節は、`draft-release` workflow が生成する Actions artifact と、公開済み GitHub Release asset の
双方の運用正本である。公開済み `v0.1.0-rc.1` archive 内の `OPERATIONS.md` は immutable な
published artifact bytes であり、本修正では差し替えない。本節の更新は main と将来の candidate に
適用する。
RC version の正本は workspace package version であり、現在の候補は `0.1.0-rc.3` とする。
platform support policy は [09-mvp-scope.md §1.2](09-mvp-scope.md) だけを正本とし、
macOS / Linux は `supported`、Windows は `experimental` とする。

`draft-release` workflow が生成する per-target Actions artifact は、同じ target 用の次の files を
一組として保持する。

```text
kio-0.1.0-rc.3-<target>.tar.gz
kio-0.1.0-rc.3-<target>.checksums.json
smoke.json
```

`smoke.json` は workflow run 内部の smoke evidence であり、GitHub Release asset として公開しない。
公開済み [`v0.1.0-rc.1` GitHub pre-release](https://github.com/ttokunaga-ja/kio/releases/tag/v0.1.0-rc.1)
の公開 asset は、`aarch64-apple-darwin` / `x86_64-unknown-linux-gnu` /
`x86_64-pc-windows-msvc` の 3 target それぞれの archive + checksums sidecar、合計 6 files のみである。

archive には展開後の `bin/kio` (`bin/kio.exe` on Windows)、`LICENSE.md`、
`NOTICE.txt`、`TRADEMARKS.md`、本書を写した `OPERATIONS.md`、canonical provenance、
CycloneDX SBOM、dependency / license inventory、dependency audit receipt、内部 checksum
manifest を含める。外部 `checksums.json` は archive 自身の SHA-256 と内部の binary / SBOM /
provenance / checksum digest を同時に束縛する。archive 自身の digest を archive 内へ自己参照で
埋め込まず、外部 sidecar を一組として検証することで循環を作らない。

`dependency-audit.json` は固定版 `cargo-deny` による offline の bans / licenses / sources 検査の
receipt である。P3 draft は advisory database を使用せず、provenance と receipt の
`advisory_database` は `null` とするため、脆弱性 advisory scan を実施したという主張はしない。
将来 advisory 検査を追加する場合は、database revision を provenance へ固定する必要がある。

Rust verifier は candidate SHA、lockfile digest に加え、受理した workflow run の log / receipt へ
独立に固定した archive SHA-256 を期待値として受け取り、archive と sidecar の組を検査する。
download した sidecar に書かれた digest を、そのまま `--expected-archive-sha256` の信頼根にしては
ならない。entry の重複、absolute path、`..`、backslash separator、symlink、非 canonical tar header、
非 canonical JSON、digest 差し替え、binary の build binding と provenance の不一致を一つでも検出した
場合は展開前に拒否する。

```text
kio-eval release verify \
  --archive <kio-...tar.gz> \
  --checksums <kio-...checksums.json> \
  --expected-archive-sha256 <accepted run receipt の SHA-256> \
  --source-repo <clean exact-candidate checkout> \
  --expected-commit <full candidate SHA> \
  --expected-lock-sha256 <Cargo.lock SHA-256>
```

`kio-eval` は release engineering 用の dev-only tool であり、利用者向け archive には含めない。
通常の development build は明示的に `unbound` であり、packager は受理しない。RC build は
version、full commit SHA、Git tree、`Cargo.lock` / `rust-toolchain.toml` の SHA-256、Rust version、
target triple、`all-features`、`release` profile を binary へ束縛し、packager と verifier の双方が
一致を確認する。`--source-repo` を指定した verifier は commit、Git tree、workspace version、lockfile、
toolchain file の binding を clean checkout から独立に再導出する。Git authority は tracked tree / index
と exact commit であり、source tree / index に変更がある build・package・source verification は拒否する。

binary binding と provenance は schema v2 で、target によって次の closed な `repro_recipe` を必須にする。
古い binding/provenance schema や target と一致しない recipe は受理しない。

```text
x86_64-unknown-linux-gnu = linux-rustc-default-v1
aarch64-apple-darwin = macos-rust-lld-no-uuid-macos11-sdk26.5-25F70-v2
x86_64-pc-windows-msvc = windows-msvc-brepro-v1
```

MSVC candidate build は `CARGO_ENCODED_RUSTFLAGS` を ASCII Unit Separator (`0x1f`) で区切り、
正確に `-C`、`link-arg=/Brepro` を渡す。これは rustc の stable な encoded rustflags 形式であり、
ambient Rust flags、compiler wrapper、target linker override、および locked graph の native C/asm
compiler・archiver・flags・dependency build override を継承せず、Cargo command-line config で `rustc`、
wrapper 無効、Windows の `link.exe` を固定する。bare tool 名は workflow が提供する trusted
Rust/C/MSVC toolchain の `PATH` から解決し、Windows SDK/MSVC探索用の `LIB` / `INCLUDE` と
registry/git cache は lock-bound な create-only Cargo home へ regular-file copy するが、ambient
`CARGO_HOME` の config/credentials は受理しない。candidate Cargo は filesystem root から absolute
manifest path で起動するため repository/ancestor `.cargo/config*` も探索せず、ambient `CARGO_*`
configuration environment も継承しない。一方、MSVCの `CL` / `_CL_` / `LINK` / `_LINK_` による
追加option注入は拒否する。Windows MSVC
artifact の packager と verifier は PE32+ を厳格に
parse し、`IMAGE_DEBUG_TYPE_REPRO` (kind 16) を必須にする。欠落・破損・非 PE32+ は warning や skip
ではなく fail-closed である。Linux は既定 rustc recipe、macOS は既存の pinned `rust-lld`、
`linker-flavor=ld64.lld`、`-no_uuid` と `MACOSX_DEPLOYMENT_TARGET=11.0` を維持する。

macOS recipe v2 は Apple SDK **26.5 / build 25F70** を必須にする。固定の `/usr/bin/xcrun`
で `--sdk macosx26.5` を指定し、ambient `SDKROOT` / `DEVELOPER_DIR` を継承せず、発見した
canonical SDK と `SDKSettings.json`、`SystemVersion.plist` の version/build を照合する。
CLT または `/Applications/Xcode*.app` の標準 SDK 配置だけを受理し、root 所有、非 group/world
writable、ACL なしの authority を検証する。例外は標準の `/Applications` 自体の root:admin
(gid 80)・0775 のみで、Xcode bundle や SDK 内部には適用しない。これは信頼済み管理者が管理する
host installation を前提とする境界であり、全 SDK 内容の暗号学的 hash を束縛したという主張ではない。
検証済み root を子 Cargo の `SDKROOT` に明示設定し、Rust linker と native C dependencies に共有する。
旧 recipe、SDK 不在、metadata 不一致は Cargo 起動前に拒否し、既定 SDK への fallback は行わない。
recipe に SDK release identity を含めるため、他 OS 上の artifact verification は local SDK を必要としない。
macOS workflow は `macos-26` を明示し、同 SDK のインストールを前提とする。ephemeral CI runner だけは
固定 Rust toolchain 導入後、独立した `kio-ci` の `kio-prepare-macos-sdk` だけを非特権で locked build し、
他の repository crate の build 前に環境を消去した sudo で実行する。固定 Xcode 26.5 内の全 SDK tree と
metadata を事前検証し、descriptor に束縛した所有者・permission・ACL 正規化と独立した再検証に成功した場合だけ
`xcode-select` を切り替える。引数・SDK override・fallback はない。開発者 host ではこの CI helper を実行せず、
通常の release validator は host の `xcode-select` や global environment を変更しない。


## 12.1 macOS / Linux の install と uninstall

verification 済み archive を新しい directory へ展開し、archive 内 binary だけを導入する。
build tree の `target/release` を直接 install してはならない。

```sh
tar -xzf kio-0.1.0-rc.3-<target>.tar.gz
./kio-0.1.0-rc.3-<target>/bin/kio --version
install -d "$HOME/.local/bin"
install -m 0755 ./kio-0.1.0-rc.3-<target>/bin/kio "$HOME/.local/bin/kio"
```

`$HOME/.local/bin` を `PATH` へ追加する操作は shell 設定の所有者が明示的に行う。system directory
への install や管理者権限は要求しない。uninstall は導入した binary だけを削除する。

```sh
rm "$HOME/.local/bin/kio"
```

uninstall は利用者の scope 内にある `.kio`、device registry、cache を自動削除しない。これらは
binary と別の user data であり、利用者の明示判断なしに消してはならない。

## 12.2 Windows experimental の install と uninstall

PowerShell で verification 済み archive を新しい directory へ展開し、user-local directory へ
`kio.exe` を copy する。PATH の永続変更は自動化しない。

```powershell
tar -xzf kio-0.1.0-rc.3-x86_64-pc-windows-msvc.tar.gz
New-Item -ItemType Directory -Force "$env:LOCALAPPDATA\Kio\bin" | Out-Null
Copy-Item ".\kio-0.1.0-rc.3-x86_64-pc-windows-msvc\bin\kio.exe" "$env:LOCALAPPDATA\Kio\bin\kio.exe"
& "$env:LOCALAPPDATA\Kio\bin\kio.exe" --version
```

Windows RC の導入後も、自動 child-scope mutation は要求しない。直接選択した scope で次の手動経路
だけを用いる。

```powershell
kio init <scope-path>
Set-Location <scope-path>
kio index --approve --offline
```

uninstall は `Remove-Item "$env:LOCALAPPDATA\Kio\bin\kio.exe"` で binary だけを削除する。
`.kio`、registry、cache は macOS / Linux と同様に残す。

## 12.3 signing status

P3 draft artifact は全 platform で publisher identity を証明する signature を持たない。macOS arm64
artifact には実行可能性のため `rust-lld` が生成する **ad-hoc signature** があるが、certificate、
Team ID、publisher identity はなく、**not notarized** である。これは linker output の一部であり、
別の `codesign --sign` 処理は実行しない。Windows artifact は **Authenticode unsigned**、Linux
artifact に detached signature はない。この違いを provenance の閉じた platform-specific signing
fields に記録する。credential、Apple notarization、Windows certificate、Sigstore 等の signing 処理は、
別の明示承認と鍵管理方針が確定するまで実行しない。checksum / provenance は、独立に保持した archive
SHA-256 と組み合わせて改ざん検出と同一性確認を提供するが、publisher identity の代替ではない。
