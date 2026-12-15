# 性能ベンチマークと競合比較（2026年11月30日時点）

## 計測方法

- コマンド: `node tools/bench.mjs --records 100000 --concurrency 64`（毎回新しい組織・アプリを作成）
- データ: 1アプリ **10万レコード**（文字列・数値×2・計算・ドロップダウン・日付・チェックボックス・複数行）
- 環境: Windows 11 / 12 論理コア / Rust release ビルド / ベンチマーククライアントも同一マシン（ネットワーク遅延なし）
- 各操作は30回計測（ウォームアップ1回を除く）。レスポンスは gzip/brotli 圧縮・JSON デコードまで含む

## 結果（10万レコード）

| 操作 | 最適化前 p50 | **現在 p50** | 現在 p95 | 要件 |
|---|---:|---:|---:|---|
| 一覧100件（既定順） | 13.8 ms | **9.3 ms** | 11.4 ms | 2秒以内 |
| 一覧100件（5万件目から） | 17.6 ms | **10.9 ms** | 15.2 ms | 2秒以内 |
| 数値フィールドで並び替え | 143.1 ms | **11.0 ms** | 12.3 ms | |
| 日付フィールドで並び替え | 136.5 ms | **10.2 ms** | 11.8 ms | |
| ドロップダウン絞り込み＋件数 | 113.0 ms | **5.7 ms** | 7.1 ms | |
| 数値の範囲絞り込み | 138.4 ms | **4.8 ms** | 5.4 ms | |
| チェックボックス絞り込み | 108.1 ms | **40.1 ms** | 51.9 ms | |
| キーワード検索（日本語） | 141.3 ms | **1.7 ms** | 2.5 ms | |
| キーワード検索（希少語） | 136.8 ms | **3.6 ms** | 4.1 ms | |
| 集計（区分別件数＋合計） | 253.0 ms | **127.7 ms** | 150.5 ms | |
| 集計（月別） | 200.8 ms | **190.4 ms** | 217.1 ms | |
| レコード1件取得 | 1.4 ms | **1.2 ms** | 2.3 ms | |
| レコード作成 | 1.9 ms | **2.8 ms** | 10.7 ms | 1秒以内 |
| レコード更新 | 1.4 ms | **2.2 ms** | 16.0 ms | 1秒以内 |
| 同時実行（読み80%/書き20%） | 78 req/s @32並列 | **342〜411 req/s** | p95 349 ms @64並列 | 同時接続に耐える |
| CSV 取込 | — | **約6,400件/秒** | | |

最適化前は「1テナント1接続・JSON 全走査」の Phase 0 初版。
作成・更新がわずかに遅くなったのは、索引（式インデックス・全文検索・複数値表）とアウトボックスを同じトランザクションで更新するようにしたためで、その分、一覧・検索が 10〜80 倍速くなっている。

### 効いた最適化

1. **読み取り接続プール**（WAL で読み取りを並列化）: 同時実行スループット 78 → 411 req/s（5.3倍）
2. **アプリごとの部分式インデックス自動作成**: `CREATE INDEX … ON records(tenant_id, json_extract(data,'$.x'), id) WHERE app_id = N`。並び替え・絞り込みが全件走査から索引探索に（13〜29倍）
3. **FTS5 trigram 全文検索**: 日本語の部分一致を索引化（83倍）
4. **複数値索引表 `record_multi`**: チェックボックス・ユーザー選択・作業者の絞り込み（2.7倍）
5. **応答圧縮と静的アセットの長期キャッシュ**

## 同一環境での実測比較: 現場OS vs NocoDB vs Directus（2026年11月30日）

kintone・Airtable・Notion は SaaS のみで同じマシンに置けない（負荷計測も規約上不適切）ため、
**セルフホスト可能な代表的競合**を同じPCで動かし、**同じ10万件のデータに同じ操作**を行って比較した。

- **NocoDB** 0.301.3（npm `nocodb`。Airtable 代替として最も普及している OSS のノーコードDB）
- **Directus** 12.7.0（npm `directus`。データベースから管理画面・API を作る OSS のアプリ基盤）

| 操作（10万件, p50。括弧内は現場OSの速さ） | 現場OS | NocoDB 0.301.3 | Directus 12.7.0 |
|---|---:|---:|---:|
| データ投入（10万件） | **12.5 秒** | 67.2 秒（5.4倍） | 86.2 秒（6.9倍） |
| 一覧100件 | **10.6 ms** | 20.8 ms（2.0倍） | 15.1 ms（1.4倍） |
| 一覧100件（5万件目から） | **12.6 ms** | 21.7 ms（1.7倍） | 19.6 ms（1.6倍） |
| 数値で並び替え | **8.1 ms** | 53.2 ms（6.6倍） | 31.4 ms（3.9倍） |
| 日付で並び替え | **8.7 ms** | 50.7 ms（5.8倍） | 31.5 ms（3.6倍） |
| 選択肢で絞り込み＋件数 | **5.8 ms** | 42.5 ms（7.3倍） | 23.3 ms（4.0倍） |
| 数値の範囲で絞り込み | **4.2 ms** | 42.8 ms（10.2倍） | 19.5 ms（4.6倍） |
| 複数選択で絞り込み | **8.9 ms** | 54.3 ms（6.1倍） | 21.6 ms（2.4倍） |
| 部分一致検索 | **4.1 ms** | 67.2 ms（16.5倍） | 41.7 ms（10.2倍） |
| 1件取得 | **1.5 ms** | 5.0 ms（3.3倍） | 4.5 ms（3.0倍） |
| 1件作成 | **2.4 ms** | 15.0 ms（6.2倍） | 12.8 ms（5.2倍） |
| 1件更新 | **1.7 ms** | 15.1 ms（9.1倍） | 13.1 ms（7.9倍） |
| 同時32並列スループット（読み80%/書き20%） | **340 req/s** | 52 req/s（6.6倍） | 70 req/s（4.9倍） |

**計測した2製品に対し、全13項目で現場OSが上回った**（操作ごとに1.4〜16.5倍、スループット4.9〜6.6倍）。
結果の正しさ確認として、3製品とも「区分=開発」の件数が 20,000 件で一致した。
生データ: [bench-results/compare-nocodb-directus-2026-11-30.json](bench-results/compare-nocodb-directus-2026-11-30.json)

補足: 最初の Directus 計測では「複数選択で絞り込み」だけ現場OSが負けていた（44.2 ms 対 21.1 ms）。
原因は件数集計で一致した約3.3万件をすべて本体表で確認していたことで、条件が複数値フィールド1つだけの場合は
索引表 `record_multi` だけで件数と表示順を求めるよう改善し、8.9 ms になった（上表はこの改善後の同一回の計測）。

### 条件（公平性のために揃えたこと）

- 同じマシン（Windows 11 / 12論理コア）で、1製品ずつ順番に計測。ベンチマーククライアントも同じ（[tools/compare-bench.mjs](../tools/compare-bench.mjs)）
- データストアは上表の3製品とも SQLite（NocoBase は下記のとおり PostgreSQL）。すべて 127.0.0.1 で待ち受け、外部通信なし（NocoDB はテレメトリ・エラー送信、Directus はテレメトリを無効化）
- 列構成は同じ（文字列・数値×2・単一選択・日付・複数選択・長文）、投入データは同じ関数で生成
- 一覧系の操作は、3製品とも該当件数（総数）を同時に返させている（現場OSは常に返す。NocoDB は `pageInfo.totalRows`、Directus は `meta=filter_count`）
- 各操作はウォームアップ1回の後20回計測し p50 を比較。応答の JSON 受信・デコードまで含む
- 一括投入の単位は各製品で動く値（現場OS: CSV 5000行、NocoDB: 100件（1000件だと SQLite の式サイズ上限エラー）、Directus: 500件）
- レート制限: NocoDB は Redis 構成時のみ有効で今回は無効、Directus は `RATE_LIMITER_ENABLED=false`（制限で遅くなったのではない）

### NocoBase 2.2.53（PostgreSQL 17.12）との比較

NocoBase（kintone に最も近い OSS のノーコード業務アプリ基盤）は SQLite に対応していないため、
公式配布の PostgreSQL 17.12（Windows バイナリ、127.0.0.1 のみで待ち受け）を同じPCに用意し、本番モード（`APP_ENV=production`、テレメトリ無効）で計測した。
現場OS は従来どおり SQLite。つまり NocoBase には推奨構成の本格的なデータベースサーバーを使わせたうえでの比較になる。

| 操作（10万件, p50） | 現場OS | NocoBase 2.2.53 | 現場OS の速さ |
|---|---:|---:|---:|
| データ投入（10万件） | **13.2 秒** | 583.3 秒 | **44.1倍** |
| 一覧100件 | **10.7 ms** | 18.6 ms | **1.7倍** |
| 一覧100件（5万件目から） | **14.7 ms** | 21.3 ms | **1.4倍** |
| 数値で並び替え | **11.0 ms** | 63.7 ms | **5.8倍** |
| 日付で並び替え | **10.4 ms** | 64.7 ms | **6.2倍** |
| 選択肢で絞り込み＋件数 | **5.9 ms** | 22.5 ms | **3.8倍** |
| 数値の範囲で絞り込み | **5.4 ms** | 21.0 ms | **3.9倍** |
| 複数選択で絞り込み | **8.9 ms** | 30.3 ms | **3.4倍** |
| 部分一致検索 | **5.0 ms** | 65.8 ms | **13.2倍** |
| 1件取得 | **0.8 ms** | 5.3 ms | **6.7倍** |
| 1件作成 | **1.3 ms** | 7.1 ms | **5.5倍** |
| 1件更新 | **1.4 ms** | 7.8 ms | **5.8倍** |
| 同時32並列スループット | **363 req/s** | 128 req/s | **2.8倍** |

**NocoBase に対しても全13項目で上回った**。件数（区分=開発）はどちらも 20,000 件で一致。
NocoBase の一覧は `pageSize=100`（件数 `meta.count` 付き）、一括投入は `create` に500件の配列を渡す方式で行った。
生データ: [bench-results/compare-nocobase-2026-11-30.json](bench-results/compare-nocobase-2026-11-30.json)

### Baserow 2.4.3 との比較（参考値・2026年12月1日）

Baserow は Docker 前提だが、このPCでは仮想化機能が無効で Docker/WSL を使えないため、
**公式ソース（タグ 2.4.3）を Windows 上でそのまま動かす非公式構成**で計測した。条件:

- オープンソース版のみ（`BASEROW_OSS_ONLY=1`）、PostgreSQL 17.12 と Redis 8.12（Windows 版）を 127.0.0.1 で使用
- API サーバーは uvicorn（ASGI）。Windows では複数ワーカー起動が失敗するため **1ワーカー**（公式 Docker 既定は3ワーカー）
- Windows に無い `os.register_at_fork` を何もしない関数で補う起動時シム、PostgreSQL 配布物で欠けていた UTC タイムゾーン定義の補完を行った（Baserow のコード自体は無改変）
- DB 接続の再利用（`BASEROW_CONN_MAX_AGE=300`）を有効にした（Baserow に有利な設定）

| 操作（10万件, p50） | 現場OS | Baserow 2.4.3 | 現場OS の速さ |
|---|---:|---:|---:|
| データ投入（10万件） | **10.0 秒** | 207.7 秒 | 20.8倍 |
| 一覧100件 | **5.4 ms** | 90.3 ms | 16.6倍 |
| 一覧100件（5万件目から） | **7.9 ms** | 97.9 ms | 12.3倍 |
| 数値で並び替え | **5.5 ms** | 121.7 ms | 22.0倍 |
| 日付で並び替え | **5.7 ms** | 119.3 ms | 20.9倍 |
| 選択肢で絞り込み＋件数 | **2.9 ms** | 106.1 ms | 36.0倍 |
| 数値の範囲で絞り込み | **2.3 ms** | 99.7 ms | 44.2倍 |
| 複数選択で絞り込み | **4.8 ms** | 162.4 ms | 33.9倍 |
| 部分一致検索 | **2.3 ms** | 122.1 ms | 53.9倍 |
| 1件取得 | **0.6 ms** | 70.5 ms | 119.6倍 |
| 1件作成 | **1.1 ms** | 172.1 ms | 161.7倍 |
| 1件更新 | **1.1 ms** | 186.1 ms | 176.3倍 |
| 同時32並列スループット | **694 req/s** | 26 req/s | 26.8倍 |

**全13項目で現場OSが上回り、件数（区分=開発）はどちらも 20,000 件で一致**。
ただし、この構成では Baserow の認証付き API が**どの操作でも最低約70ms**かかっており（認証不要の `/api/settings/` は約4ms）、
Windows 非公式構成に起因する固定的な遅延を含んでいる可能性が高い。**倍率の大きさは Baserow 本来の性能を表すものではなく、参考値として扱うこと。**
公式の Linux/Docker 環境での再計測は、PCの仮想化機能を有効にした後に行う予定。
生データ: [bench-results/compare-baserow-2026-12-01.json](bench-results/compare-baserow-2026-12-01.json)

### まとめ

同じPCで計測した **OSS 競合4製品（NocoDB / Directus / NocoBase / Baserow）すべてに対し、全13項目で現場OSが上回った**。
NocoDB・Directus・NocoBase は各製品の推奨または既定に近い構成での比較、Baserow は上記の非公式構成での参考値。

### 計測できなかった競合

- **kintone / Airtable / Notion**: SaaS のみ。同じ条件での負荷計測には有料アカウントが必要で、規約上も大量アクセスは不適切なため、下の「公開されている仕様・料金」で比較

### 再現方法

```powershell
node tools/compare-bench.mjs --genba http://127.0.0.1:8092 --nocodb http://127.0.0.1:8095 --directus http://127.0.0.1:8099 --records 100000
```

現場OS は `GENBA_ALLOW_SIGNUP=true` で起動する（ベンチマークが新規登録 API を使うため）。
NocoDB は `npm install nocodb@0.301.3 express@4` した別フォルダで `NC_DISABLE_TELE=true` などを設定して `Noco.init()` で起動。
Directus は `npm install directus@12.7.0` した別フォルダで `DB_CLIENT=sqlite3 TELEMETRY=false RATE_LIMITER_ENABLED=false` を設定して `directus bootstrap` → `directus start`（管理者メールは `.test` ドメインだと拒否されるため `example.com` を使用）。

## 競合との比較（公開されている仕様・料金）

| | **現場OS** | kintone | Airtable | Notion | NocoDB / Baserow |
|---|---|---|---|---|---|
| 料金 | **無料** | ライト ¥1,000 / スタンダード ¥1,800 /人・月、**最低10ユーザー**（スタンダード最低 ¥18,000/月） | Free あり（制限大）/ 有料はユーザー課金 | Free あり / 有料はユーザー課金 | OSS はセルフホスト無料、クラウドは有料プランあり |
| 1回で取得できる件数 | **500件** | 500件 | 100件 | 100件 | 設定による |
| 1回で書き込める件数 | 500件（一括編集）/ 1万行（CSV） | 100件 | 10件 | 1件 | 設定による |
| API 呼び出し上限 | **上限なし**（自分のサーバーの性能まで。実測 340〜410 req/s） | **1アプリ1日1万回**、同時100リクエスト/ドメイン | **1ベース毎秒5回**（全プラン共通）、Free は月1,000回 | 平均毎秒3回程度 | NocoDB は既定で毎秒5回/ユーザー、Baserow セルフホストは無制限 |
| レコード数上限（無料） | 上限なし（ディスク容量まで） | 無料プランなし | **1ベース1,000件** | — | NocoDB Cloud Free 1,000件 |
| 一覧のオフセット上限 | なし | 1万件まで | カーソル方式 | カーソル方式 | — |
| 日本語の部分一致検索 | 索引あり（1.7ms / 10万件） | あり | あり | あり | あり |
| 承認フロー（条件分岐） | ✅ | ✅ | 自動化で代替 | ✗ | ✗（または限定的） |
| 署名付き Webhook ＋自動再送 | ✅（HMAC-SHA256・最大6回） | ✅ | ✅ | 限定的 | ✅ |
| テナント（組織）ごとの物理DB分離 | ✅（1組織1ファイル） | — | — | — | — |

出典:
- kintone の API 制限: [Kintone REST API Overview](https://kintone.dev/en/docs/kintone/rest-api/overview/kintone-rest-api-overview/), [Limits in Kintone](https://get.kintone.help/k/en/admin/limitation/limit.html), [How to Avoid Kintone REST API limits](https://kintone.dev/en/tutorials/development-productivity/how-to-avoid-kintone-rest-api-limits/)
- kintone の料金（2026年）: [kintoneの料金は結局いくら？【2026年版】](https://ichioshi.jp/kintone-price-2026/), [kintone 料金プランと選び方【2026年版】](https://nocoderi.co.jp/2025/04/03/kintone-monthly-pricing-plan-guide/)
- Airtable: [Rate limits - Airtable Web API](https://airtable.com/developers/web/api/rate-limits), [Managing API call limits in Airtable](https://support.airtable.com/articles/7735693959-managing-api-call-limits-in-airtable)
- Notion: [Notion API rate limits: surviving 3 requests per second](https://novumos.app/learn/notion-api-rate-limits)
- Baserow / NocoDB: [Baserow FAQ](https://baserow.io/faq), [NocoDB API Errors and Rate Limits](https://nocodb.com/docs/apis/errors)

※ 競合の数値は各社が公開している仕様の上限であり、同一環境での速度比較ではない。現場OS の数値は上記の自社計測。
※ 競合のサービスに負荷をかける計測は行っていない（利用規約上も不適切なため）。

## 再現方法

```powershell
cd backend; cargo build --release
```

```powershell
$env:GENBA_DATA_DIR="$env:TEMP\genba-bench"; .\backend\target\release\genba-os.exe
```

```powershell
node tools/bench.mjs --records 100000 --concurrency 64
```
