// 编译引擎的 wasm 后端并拷到 public/：node tools/build-wasm.mjs
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.join(here, '..', '..');
const target = process.env.CARGO_TARGET_DIR ?? path.join(root, 'target');
const r = spawnSync('cargo', ['build', '-p', 'sa-engine-wasm', '--release', '--target', 'wasm32-unknown-unknown'], { cwd: root, stdio: 'inherit', shell: true });
if (r.status !== 0) process.exit(r.status ?? 1);
const from = path.join(target, 'wasm32-unknown-unknown', 'release', 'sa_engine_wasm.wasm');
fs.mkdirSync(path.join(here, '..', 'public'), { recursive: true });
fs.copyFileSync(from, path.join(here, '..', 'public', 'sa_engine_wasm.wasm'));
console.log(`→ public/sa_engine_wasm.wasm (${(fs.statSync(from).size / 1024).toFixed(0)} KB)`);
