# 現場OS

[![CI](https://github.com/yuimaruofbook/genba-os/actions/workflows/ci.yml/badge.svg)](https://github.com/yuimaruofbook/genba-os/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yuimaruofbook/genba-os)](https://github.com/yuimaruofbook/genba-os/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

日報・経費精算・稟議・案件管理などの業務アプリを、プログラミングなしで作れる無料のオープンソースソフトです。kintone のように、フォーム・一覧・承認フロー・自動化を画面で組み立てます。自分のPCだけで動き、データは外に出ません（外部連携やクラウドの AI を設定した場合を除く）。

![ホーム画面](docs/images/home.png)

## インストール

### Windows（10 / 11、64ビット）

1. [最新リリース](https://github.com/yuimaruofbook/genba-os/releases/latest)から **`genba-os-setup-windows-x64.exe`** をダウンロードして実行します。管理者権限は不要です。
2. スタートメニューの「現場OS」から起動すると、ブラウザで[初回設定](#初回設定とログイン)が開きます。

黒いウィンドウが現場OSの本体です。閉じると終了します。

> コード署名をしていないため「WindowsによってPCが保護されました」と表示されることがあります。このリポジトリのリリースから入手したものであることを確認し、「詳細情報」→「実行」を選んでください。リリースの `SHA256SUMS` でファイルを照合できます。

インストールせずに試すなら、`genba-os-portable-windows-x64.zip` を展開して `genba-os.exe` を実行します。

### macOS / Linux（x64。macOS は Apple シリコンにも対応）

```sh
curl -fsSL https://raw.githubusercontent.com/yuimaruofbook/genba-os/main/install.sh | sh
```

`genba-os` で起動します。ほかの環境では[ソースからビルド](docs/development.md)してください。

### 更新

Windows は新しいインストーラーを、macOS / Linux は同じコマンドをもう一度実行します。起動中の現場OSは自動で終了し、データはそのまま引き継がれます。更新後のデータは古いバージョンでは開けないので、先に[バックアップ](#バックアップ)を取ってください。

## 初回設定とログイン

初めて起動すると、次の順に設定します。

1. **管理者アカウントを作る**: メールアドレスと12文字以上のパスワードを決めます。セットアップコードを聞かれたら、黒いウィンドウに表示されたものを入力します。
2. **2段階認証を設定する（推奨）**: 認証アプリで QR コードを読み取り、リカバリコードを保管します。

設定が終わるとログインが必須になり、新しいメンバーは管理者の招待リンクからだけ参加できます。以前ログインなしで使っていたデータは、最初に作った管理者アカウントに引き継がれます。

**パスワードや2段階認証をなくしたとき**は、現場OSが入っているPCで仮パスワードを発行できます。2段階認証も解除されます。

```powershell
cd "$env:LOCALAPPDATA\Programs\GenbaOS"; .\genba-os.exe reset-password you@example.com
```

macOS / Linux では `genba-os reset-password you@example.com` を実行します。

ログインは現場OSの画面と API を守るもので、保存されたファイル自体は暗号化しません（連携先のパスワードや API キーは暗号化します）。PCの盗難に備えるなら、BitLocker や FileVault も有効にしてください。

## アンインストール

| | 方法 | データ |
|---|---|---|
| Windows | 設定 → アプリ → インストールされているアプリ → 現場OS → アンインストール | 削除するか確認されます（既定は残す） |
| macOS / Linux | `curl -fsSL https://raw.githubusercontent.com/yuimaruofbook/genba-os/main/install.sh \| sh -s -- --uninstall` | 残ります。末尾に `--purge` を付けると削除 |
| Windows ポータブル版 | 現場OSを終了してフォルダを削除 | フォルダ内の `data` も一緒に消えます |

データを残した場合は、再インストールすると続きから使えます。

### データの保存場所

| | 場所 |
|---|---|
| Windows | `%LOCALAPPDATA%\Programs\GenbaOS\data` |
| macOS / Linux | `~/.local/share/genba-os/data` |
| ポータブル版・ソースから起動 | フォルダ内の `data` |

## できること

![日報アプリの一覧](docs/images/records.png)

- **業務アプリの作成**: 102種の業務テンプレートから選ぶか、19種のフィールドをドラッグ＆ドロップ。計算・明細行・ルックアップ・関連レコードに対応
- **一覧と集計**: リスト・カード・カンバン・カレンダー、絞り込み、全文検索、グラフ、クロス集計、CSV 入出力、帳票の印刷
- **承認フローと権限**: 条件分岐、差し戻し、コメント、変更履歴、項目単位の閲覧・編集権限
- **自動化**: レコードの変更・スケジュール・Webhook をきっかけに、通知・更新・外部 API 呼び出しを実行（[ガイド](docs/automation.md)）
- **外部連携**: Chatwork・LINE・Slack・Teams・kintone・Backlog・freee・Notion など（[ガイド](docs/integrations.md)）
- **AI**: 説明文からのアプリ設計、自然文での検索、アシスタント。OpenAI 互換・Claude・ローカルの Ollama を選べます
- **開発者向け**: REST API、OpenAPI 3.1、Webhook、MCP サーバー
- **チーム利用**: 招待制のログイン、2段階認証、OIDC SSO、監査ログ

10万レコードでも一覧・検索は約2〜11msです（[計測条件と他製品との比較](docs/benchmark.md)）。すべての機能は[機能一覧](docs/features.md)にあります。

法務・税務・給与のテンプレートは入力を助けるためのものです。法令への適合や計算結果は、専門家や所管官庁の情報で確認してください。

## チームで使う

初期設定ではこのPCからしか開けません。ネットワークに公開するときは HTTPS のリバースプロキシの背後に置き、`GENBA_PUBLIC_URL` を設定してください。

- [本番運用チェックリスト](docs/operations.md)
- [設定（環境変数）](docs/configuration.md)

## バックアップ

- **アプリ内バックアップ（組織ごと）**: 管理コンソールからテナントDBのスナップショット（`VACUUM INTO`）を手動で作成・ダウンロードできます。サーバーを起動している間は毎日03時台（ローカル時間）にも全テナント分を自動作成し、新しい順に14世代（`data/backups/{テナントID}/YYYYMMDD-HHMMSS.sqlite3`）を保持します。**添付ファイル（`files/`）と `control.sqlite3` は含まれません。**
- **完全バックアップ**: `GENBA_DATA_DIR` 配下（`control.sqlite3`、`tenants/*.sqlite3`、`files/`）を丸ごとコピーしてください。**暗号化されたシークレットを復号するには `secret.key`（または `GENBA_SECRET_KEY`）が必要なため、`secret.key` も必ず一緒にバックアップしてください。紛失すると、自動化シークレット・接続の認証情報・AI APIキー・Webhook シークレットは復号できなくなります（再入力が必要になります）。**
- 稼働中に取る場合は `sqlite3 <db> ".backup <dest>"` を各DBに実行してください。復旧手順は [docs/architecture.md](docs/architecture.md#バックアップと復旧) を参照。

## ソースから動かす

Rust 1.85+ と Node.js 20+ が必要です。

- Windows: `現場OSを起動.bat` をダブルクリック
- macOS / Linux: `./start.sh`

変更があった分だけビルドして起動します。構成・API・テスト・リリース手順は[開発ガイド](docs/development.md)、設計は[アーキテクチャ](docs/architecture.md)を参照してください。

## 技術構成

Rust（Axum + SQLite）のサーバーに React + TypeScript の画面を埋め込んだ、1つの実行ファイルです。

## ライセンス

[MIT](LICENSE)。同梱ライブラリのライセンスは、配布物の `THIRD_PARTY_LICENSES.txt` にあります。

文中の製品名・サービス名は各社の商標または登録商標です。現場OSはこれらの企業とは関係ありません。
