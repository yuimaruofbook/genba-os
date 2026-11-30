// テスト用の Webhook 受信サーバー: node tools/webhook-receiver.mjs <port> <logfile>
// 受信したリクエストのヘッダーと本文を1行1JSONで追記する。
import http from 'node:http'
import fs from 'node:fs'

const [port, log] = process.argv.slice(2)
http
  .createServer((req, res) => {
    let body = ''
    req.on('data', (c) => (body += c))
    req.on('end', () => {
      fs.appendFileSync(log, JSON.stringify({ path: req.url, headers: req.headers, body }) + '\n')
      res.writeHead(200, { 'content-type': 'text/plain' }).end('ok')
    })
  })
  .listen(Number(port), '127.0.0.1')
