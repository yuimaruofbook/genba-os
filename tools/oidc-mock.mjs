// OIDC プロバイダーのモック（依存なし）。smoke.sh の SSO 確認用。
//
//   node tools/oidc-mock.mjs [PORT]          # 既定 18082
//   MOCK_EMAIL=alice@example.test            # login_hint が無いときのメール（既定 alice@example.test）
//   MOCK_CLIENT_ID=genba-os-smoke            # 既定 genba-os-smoke
//   MOCK_CLIENT_SECRET=smoke-secret          # 既定 smoke-secret
//
// /authorize は即座に code を付けて redirect_uri へ戻す（PKCE S256・state・nonce を保持）。
// /token は code・PKCE verifier・client 認証を検証し、起動時に生成した RSA 鍵で署名した
// id_token（alg "RS256"）を返す。公開鍵は /jwks で配布する（現場OS 側は署名を検証する）。
import http from 'node:http'
import crypto from 'node:crypto'

const port = Number(process.argv[2] ?? process.env.PORT ?? 18082)
const CLIENT_ID = process.env.MOCK_CLIENT_ID ?? 'genba-os-smoke'
const CLIENT_SECRET = process.env.MOCK_CLIENT_SECRET ?? 'smoke-secret'
const codes = new Map() // code -> { challenge, nonce, email, clientId, redirectUri, expires }
const KID = 'oidc-mock-1'
const { publicKey, privateKey } = crypto.generateKeyPairSync('rsa', { modulusLength: 2048 })
const publicJwk = { ...publicKey.export({ format: 'jwk' }), kid: KID, use: 'sig', alg: 'RS256' }

const b64url = (buf) => Buffer.from(buf).toString('base64url')
const json = (res, status, body) => {
  res.writeHead(status, { 'content-type': 'application/json' })
  res.end(JSON.stringify(body))
}

function readBody(req) {
  return new Promise((resolve) => {
    let data = ''
    req.on('data', (c) => (data += c))
    req.on('end', () => resolve(data))
  })
}

function checkClientAuth(req, params) {
  const auth = req.headers.authorization ?? ''
  if (auth.startsWith('Basic ')) {
    const decoded = Buffer.from(auth.slice(6), 'base64').toString('utf8')
    const sep = decoded.indexOf(':')
    return decoded.slice(0, sep) === CLIENT_ID && decoded.slice(sep + 1) === CLIENT_SECRET
  }
  return params.client_id === CLIENT_ID && params.client_secret === CLIENT_SECRET
}

const server = http.createServer(async (req, res) => {
  const base = `http://${req.headers.host ?? `127.0.0.1:${port}`}`
  const url = new URL(req.url, base)
  const path = url.pathname

  if (req.method === 'GET' && path === '/.well-known/openid-configuration') {
    return json(res, 200, {
      issuer: base,
      authorization_endpoint: `${base}/authorize`,
      token_endpoint: `${base}/token`,
      userinfo_endpoint: `${base}/userinfo`,
      jwks_uri: `${base}/jwks`,
      response_types_supported: ['code'],
      subject_types_supported: ['public'],
      id_token_signing_alg_values_supported: ['RS256'],
      scopes_supported: ['openid', 'email', 'profile'],
      claims_supported: ['sub', 'iss', 'aud', 'exp', 'iat', 'nonce', 'email', 'email_verified', 'name'],
      code_challenge_methods_supported: ['S256'],
    })
  }

  if (req.method === 'GET' && path === '/jwks') {
    return json(res, 200, { keys: [publicJwk] })
  }

  if (req.method === 'GET' && path === '/authorize') {
    const q = url.searchParams
    const redirectUri = q.get('redirect_uri')
    if (!redirectUri || q.get('response_type') !== 'code') return json(res, 400, { error: 'invalid_request' })
    const email = q.get('login_hint') || process.env.MOCK_EMAIL || 'alice@example.test'
    const code = crypto.randomBytes(32).toString('hex')
    codes.set(code, {
      challenge: q.get('code_challenge') ?? '',
      nonce: q.get('nonce') ?? '',
      email,
      clientId: q.get('client_id') ?? CLIENT_ID,
      redirectUri,
      expires: Date.now() + 10 * 60 * 1000,
    })
    const back = new URL(redirectUri)
    back.searchParams.set('code', code)
    if (q.get('state')) back.searchParams.set('state', q.get('state'))
    res.writeHead(302, { location: back.toString() })
    return res.end()
  }

  if (req.method === 'POST' && path === '/token') {
    const raw = await readBody(req)
    const params = Object.fromEntries(new URLSearchParams(raw))
    if (!checkClientAuth(req, params)) return json(res, 400, { error: 'invalid_client' })
    if (params.grant_type !== 'authorization_code') return json(res, 400, { error: 'unsupported_grant_type' })
    const entry = codes.get(params.code)
    codes.delete(params.code) // code は1回限り（失敗時も消費する）
    if (!entry || entry.expires < Date.now()) return json(res, 400, { error: 'invalid_grant' })
    if (params.redirect_uri && params.redirect_uri !== entry.redirectUri) return json(res, 400, { error: 'invalid_grant' })
    const computed = b64url(crypto.createHash('sha256').update(params.code_verifier ?? '').digest())
    if (!entry.challenge || computed !== entry.challenge) return json(res, 400, { error: 'invalid_grant' })
    const now = Math.floor(Date.now() / 1000)
    const header = b64url(JSON.stringify({ alg: 'RS256', typ: 'JWT', kid: KID }))
    const payload = b64url(
      JSON.stringify({
        iss: base,
        sub: `mock-${entry.email}`,
        aud: entry.clientId,
        exp: now + 3600,
        iat: now,
        nonce: entry.nonce,
        email: entry.email,
        email_verified: true,
        name: entry.email.split('@')[0],
      }),
    )
    const signingInput = `${header}.${payload}`
    const signature = b64url(crypto.sign('RSA-SHA256', Buffer.from(signingInput), privateKey))
    return json(res, 200, {
      access_token: 'mock-access-token',
      token_type: 'Bearer',
      expires_in: 3600,
      id_token: `${signingInput}.${signature}`,
    })
  }

  return json(res, 404, { error: 'not_found' })
})

server.listen(port, '127.0.0.1', () => {
  console.log(`oidc-mock listening on http://127.0.0.1:${port} (client_id=${CLIENT_ID})`)
})
