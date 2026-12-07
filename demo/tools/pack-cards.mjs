// 把演示用到的牌脚本打成一个文本包：demo/public/cards.txt
// 用法：node tools/pack-cards.mjs <牌脚本目录> [衍生物目录]
// 牌包格式：每张牌前一行 `@@@@ card`，每个衍生物前一行 `@@@@ token <名>`。
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const cardsDir = process.argv[2];
const tokensDir = process.argv[3] ?? (cardsDir ? path.join(cardsDir, '..', 'tokens') : undefined);
if (!cardsDir) {
  console.error('用法：node tools/pack-cards.mjs <牌脚本目录> [衍生物目录]');
  process.exit(2);
}

const decks = JSON.parse(fs.readFileSync(path.join(here, '..', 'src', 'decks.json'), 'utf8'));
const names = [...new Set(decks.flatMap((d) => d.cards.map(([n]) => n)))];
const stem = (n) => n.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_|_$/g, '');

const out = [];
const tokens = new Set();
for (const n of names) {
  const f = path.join(cardsDir, stem(n)[0], `${stem(n)}.txt`);
  if (!fs.existsSync(f)) throw new Error(`找不到 ${n} 的脚本：${f}`);
  const text = fs.readFileSync(f, 'utf8').replace(/\r\n/g, '\n');
  out.push('@@@@ card\n' + text.trimEnd() + '\n');
  for (const m of text.matchAll(/TokenScript\$\s*([^\s|]+)/g)) for (const t of m[1].split(',')) tokens.add(t);
}
for (const t of tokens) {
  const f = path.join(tokensDir, `${t}.txt`);
  if (fs.existsSync(f)) out.push(`@@@@ token ${t}\n` + fs.readFileSync(f, 'utf8').replace(/\r\n/g, '\n').trimEnd() + '\n');
}
fs.writeFileSync(path.join(here, '..', 'public', 'cards.txt'), out.join(''));
console.log(`${names.length} 张牌、${tokens.size} 个衍生物 → public/cards.txt`);
