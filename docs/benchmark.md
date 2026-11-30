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

## 同一環境での実測比較: 現場OS vs NocoDB（2026年11月30日）

kintone・Airtable・Notion は SaaS のみで同じマシンに置けない（負荷計測も規約上不適切）ため、
**セルフホスト可能な代表的競合の NocoDB**（npm `nocodb` 0.301.3、2026年11月時点の最新版）を同じPCで動かし、
**同じ10万件のデータに同じ操作**を行って比較した。

| 操作（10万件, p50） | 現場OS | NocoDB 0.301.3 | 現場OS の速さ |
|---|---:|---:|---:|
| データ投入（10万件） | **11.4 秒** | 59.3 秒 | **5.2倍** |
| 一覧100件 | **7.3 ms** | 14.3 ms | **2.0倍** |
| 一覧100件（5万件目から） | **8.9 ms** | 18.3 ms | **2.1倍** |
| 数値で並び替え | **7.3 ms** | 44.6 ms | **6.1倍** |
| 日付で並び替え | **8.3 ms** | 43.7 ms | **5.3倍** |
| 選択肢で絞り込み＋件数 | **4.6 ms** | 35.0 ms | **7.6倍** |
| 数値の範囲で絞り込み | **4.2 ms** | 35.1 ms | **8.4倍** |
| 複数選択で絞り込み | **36.7 ms** | 46.9 ms | **1.3倍** |
| 部分一致検索 | **3.8 ms** | 52.3 ms | **13.9倍** |
| 1件取得 | **1.5 ms** | 4.8 ms | **3.3倍** |
| 1件作成 | **2.6 ms** | 13.5 ms | **5.2倍** |
| 1件更新 | **2.7 ms** | 14.7 ms | **5.5倍** |
| 同時32並列スループット（読み80%/書き20%） | **390 req/s** | 59 req/s | **6.6倍** |

**全13項目で現場OSが上回った**（1.3〜13.9倍、スループット6.6倍）。
結果の正しさ確認として、両システムで「区分=開発」の件数がどちらも 20,000 件で一致した。
生データ: [bench-results/compare-nocodb-2026-11-30.json](bench-results/compare-nocodb-2026-11-30.json)

### 条件（公平性のために揃えたこと）

- 同じマシン（Windows 11 / 12論理コア）・同じ時刻帯に、片方ずつ計測。ベンチマーククライアントも同じ（[tools/compare-bench.mjs](../tools/compare-bench.mjs)）
- データストアはどちらも SQLite（NocoDB の既定構成）。どちらも 127.0.0.1 で待ち受け、外部通信なし（NocoDB はテレメトリ・エラー送信を無効化）
- 列構成は同じ（文字列・数値×2・単一選択・日付・複数選択・長文）、投入データは同じ関数で生成
- 各操作はウォームアップ1回の後20回計測し p50 を比較。応答の JSON 受信・デコードまで含む
- NocoDB の一括投入は1回1000件だと SQLite の式サイズ上限エラーになるため、1回100件で投入（同製品で動く最大の単位を使用）
- NocoDB のレート制限は Redis 構成時のみ有効で、今回の構成では無効（制限で遅くなったのではない）

### 再現方法

```powershell
node tools/compare-bench.mjs --genba http://127.0.0.1:8092 --nocodb http://127.0.0.1:8095 --records 100000
```

NocoDB は `npm install nocodb@0.301.3 express@4` した別フォルダで、`NC_DISABLE_TELE=true` などを設定して `Noco.init()` で起動した（npm 公式手順）。
Baserow も代表的な OSS 競合だが、Docker 前提のため今回の環境（Docker なし）では計測していない。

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
