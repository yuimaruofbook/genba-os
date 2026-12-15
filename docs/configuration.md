# 設定（環境変数）

| 変数 | 既定値 | 説明 |
|---|---|---|
| `GENBA_BIND` | `127.0.0.1:8080` | 待ち受けアドレス（公開時は `0.0.0.0:8080`） |
| `GENBA_DATA_DIR` | `./data` | DB・添付ファイルの保存先 |
| `GENBA_STATIC_DIR` | （exe に埋め込み） | 指定すると画面をそのフォルダから配信（開発用） |
| `GENBA_AUTH` | `password` | `password`: メール＋パスワードでログイン（初回は管理者アカウントを作成）/ `none`: ログインなし（このPC専用。このPCを使う人は誰でも全データを操作できる） |
| `GENBA_ALLOW_INSECURE_NO_AUTH` | `false` | `true` のときだけ、ログインなしモードを非ループバック宛で起動できるようにする（誰でも全データを操作できるため非推奨） |
| `GENBA_OPEN_BROWSER` | `true`（CI では `false`） | 起動時にブラウザを開く |
| `GENBA_SECURE_COOKIE` | `GENBA_PUBLIC_URL` が `https://` のとき `true`、それ以外 `false` | Cookie に Secure 属性を付けるか（本番では明示的に `true` を推奨） |
| `GENBA_ALLOW_SIGNUP` | `false` | `true` で誰でも新規登録できる（登録した人ごとに組織を作成。このときは初回設定を使わない）。`false` では招待された人だけ |
| `GENBA_MAX_UPLOAD_MB` | `10` | 添付ファイルの上限 |
| `GENBA_PUBLIC_URL` | 実際に起動したアドレス | メール内リンクに使う公開URL |
| `GENBA_MAIL` | `off` | `off` / `log`（ログに出力・開発用）/ `api`（Resend 互換 API で送信） |
| `GENBA_MAIL_API_URL` | `https://api.resend.com/emails` | メール API のエンドポイント |
| `GENBA_MAIL_API_KEY` | | メール API キー |
| `GENBA_MAIL_FROM` | `現場OS <noreply@example.com>` | 差出人 |
| `GENBA_VERIFY_EMAIL` | `GENBA_MAIL=api` のとき `true`、それ以外 `false` | `true` のとき新規登録をメール確認必須にする（パスワード認証時のみ。招待経由の登録も同じ扱い。トークンは24時間有効で保存時はハッシュ化、ログイン時の確認メール再送は10分に1回まで。`GENBA_MAIL=log` でも明示指定すれば有効） |
| `GENBA_WEBHOOK_ALLOW_PRIVATE` | `false` | 社内ネットワーク宛て・http の Webhook を許可（セルフホスト用） |
| `GENBA_MCP_ALLOW_STDIO` | [このPCを1人で使う構成](#このpcを1人で使う構成)のみ `true` | このPCでコマンドを起動する stdio MCP を許可 |
| `GENBA_MCP_ALLOW_CUSTOM_COMMAND` | `false` | `GENBA_AUTH=password` のとき、テナントが自由なコマンドを指定する汎用 stdio MCP を許可（`GENBA_MCP_ALLOW_STDIO=true` と併用した場合のみ有効。このPCを1人で使う構成では許可） |
| `GENBA_DB_READERS` | CPU数（2〜8） | 1DBあたりの読み取り接続数 |
| `GENBA_MAX_OPEN_TENANTS` | `512` | 同時に開くテナントDBの上限（超えたら使われていない順に閉じる） |
| `GENBA_SECRET_KEY` | | 暗号化キー（base64 44文字または hex 64文字の32バイト）。未指定なら `データフォルダ/secret.key` を初回起動時に自動生成。自動化シークレット・接続の認証情報・AI APIキー・Webhook シークレットの保存に使う |
| `GENBA_RATE_LIMIT` | `on` | `off` でレート制限（登録・ログイン・AI・Webhook 受信・アップロード）を無効化 |
| `GENBA_TRUST_PROXY` | `false` | `true` のときだけ `X-Forwarded-For` の最終ホップをクライアントIPとして信頼 |
| `GENBA_TENANT_QUOTA_MB` | `5120` | テナントあたりの添付ファイル合計容量の上限（MB） |
| `GENBA_OIDC_ISSUER` | （未指定） | OIDC SSO の発行者URL（https。http は `127.0.0.1`/`localhost` のみ）。`GENBA_OIDC_CLIENT_ID`・`GENBA_OIDC_CLIENT_SECRET` と合わせてすべて指定したときだけ SSO が有効になる（`GENBA_AUTH=password` 時） |
| `GENBA_OIDC_CLIENT_ID` | （未指定） | OIDC クライアントID |
| `GENBA_OIDC_CLIENT_SECRET` | （未指定） | OIDC クライアントシークレット |
| `GENBA_OIDC_NAME` | `SSO` | ログイン画面の SSO ボタンのラベル（「◯◯ でログイン」と表示される） |
| `GENBA_OIDC_ALLOWED_DOMAINS` | （未指定＝全ドメイン許可） | SSO ログインを許可するメールアドレスのドメイン（カンマ区切り） |
| `GENBA_OIDC_AUTO_CREATE` | `false` | `true` のときだけ、SSO で来た未登録ユーザーを新規作成する（本人専用の組織も作成）。既定では既存ユーザーのみログインできる。TOTP 有効ユーザーは SSO 後も認証コードの入力が必要 |
| `GENBA_OIDC_TRUST_EMAIL` | `false` | ID トークンに `email_verified` が無い IdP（Microsoft Entra ID など）でもメールアドレスを信頼する。`GENBA_OIDC_ALLOWED_DOMAINS` で自組織のドメインに限定することが必須 |

本番運用では HTTPS 終端（Cloudflare Tunnel / Caddy 等）の背後に置き、`GENBA_SECURE_COOKIE=true` を設定してください。本番運用のチェックリスト（公開設定・鍵管理・メール・バックアップと復旧訓練・監視・アップグレード・レート制限）は [docs/operations.md](operations.md) を参照してください。

## 初回設定とログイン

アカウントが1つもない状態で起動すると、初回設定から始まります。作成には、起動するたびに変わる**セットアップコード**が必要です。コードは起動時の表示（サーバーのログ）に出て、ブラウザを自動で開くときは自動で入力されます。ネットワークに公開したサーバーでも、ログを見られる人以外は最初の管理者になれません。

`GENBA_AUTH=none` を指定すると、ログインなしで使えます。このモードは `127.0.0.1` 以外では待ち受けません。

OIDC SSO（Google Workspace / Microsoft Entra ID 等）の設定手順は [operations.md](operations.md) の「SSO（OIDC）設定」にあります。

## このPCを1人で使う構成

次のすべてを満たす間だけ、同じPCや社内の `http://` の AI・連携先（ローカルの Ollama など）と、コマンド起動型の MCP サーバーを、追加の設定なしで使えます。

- 待ち受けが `127.0.0.1`（既定）
- `GENBA_PUBLIC_URL` が未指定か、このPCのアドレス
- `GENBA_ALLOW_SIGNUP` が `false`（既定）
- アカウントが1つだけ

メンバーが増えたら、必要に応じて `GENBA_WEBHOOK_ALLOW_PRIVATE=true` と `GENBA_MCP_ALLOW_STDIO=true` を設定してください。`GENBA_AUTH=none` のときも同じ扱いです。リバースプロキシで公開するときは、必ず `GENBA_PUBLIC_URL` を設定してください。
