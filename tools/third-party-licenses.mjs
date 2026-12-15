#!/usr/bin/env node
// 配布する実行ファイルに含まれるライブラリのライセンス文を THIRD_PARTY_LICENSES.txt にまとめる。
//   実行: node tools/third-party-licenses.mjs （frontend の npm ci が済んでいること）
import { execFileSync } from 'node:child_process'
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const meta = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked'], { cwd: join(root, 'backend'), maxBuffer: 1 << 28 }))
const pkgs = meta.packages.filter((p) => p.source).map((p) => ({ name: p.name, version: p.version, license: p.license, url: p.repository, dir: dirname(p.manifest_path) }))
for (const name of ['react', 'react-dom', 'scheduler']) {
  const dir = join(root, 'frontend/node_modules', name)
  const p = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'))
  pkgs.push({ name, version: p.version, license: p.license, url: 'https://github.com/facebook/react', dir })
}
if (pkgs.length < 50) throw new Error(`パッケージが少なすぎます: ${pkgs.length}`)

const text = pkgs.map((p) => {
  const files = readdirSync(p.dir, { withFileTypes: true }).filter((f) => f.isFile() && /^(licen[cs]e|copying|notice|copyright)/i.test(f.name))
  return [`${'='.repeat(80)}\n${p.name} ${p.version} (${p.license ?? 'see below'})\n${p.url ?? ''}`, ...files.map((f) => readFileSync(join(p.dir, f.name), 'utf8').trim())].join('\n\n')
})
writeFileSync(join(root, 'THIRD_PARTY_LICENSES.txt'), `現場OS に含まれるサードパーティ製ソフトウェア\n\n${text.join('\n\n')}\n`)
console.log(`${pkgs.length} packages`)
