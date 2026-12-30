import fs from 'node:fs';
import path from 'node:path';

const htmlPath = process.argv[2] || path.join(process.env.TEMP || '/tmp', 'redump-downloads.html');
const outPath = process.argv[3] || path.join(process.cwd(), 'src', 'shared', 'redumpSystems.json');

const html = fs.readFileSync(htmlPath, 'utf8');
const systems = [];
const seen = new Set();
const biosSlugs = new Set();

// First cell is the name; download links may sit in any later cell.
const rowRe = /<tr[^>]*>\s*<td[^>]*>([\s\S]*?)<\/td>([\s\S]*?)<\/tr>/gi;
const hrefRe = /href="([^"]*)"/gi;

let rowMatch;
while ((rowMatch = rowRe.exec(html))) {
  // Keep only the text outside tags, and decode &amp; last so nothing is decoded twice.
  const name = Array.from(rowMatch[1].matchAll(/(?:^|>)([^<>]*)/g), (match) => match[1])
    .join('')
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&')
    .replace(/\s+/g, ' ')
    .trim();
  if (!name) {
    continue;
  }

  const downloadsHtml = rowMatch[2];
  let slug;
  let hasCues = false;
  let hasSbi = false;
  let hasExtras = false;
  let hasDecrypted = false;

  let hrefMatch;
  hrefRe.lastIndex = 0;
  while ((hrefMatch = hrefRe.exec(downloadsHtml))) {
    const href = (hrefMatch[1] || '').trim();
    if (!href) {
      continue;
    }
    const pathPart = href.replace(/^https?:\/\/redump\.info/i, '');
    if (pathPart.startsWith('/datfile/')) {
      const rest = pathPart.slice('/datfile/'.length);
      if (!rest.includes('/')) {
        slug = rest;
      }
    } else if (pathPart.startsWith('/cues/')) {
      hasCues = true;
      const rest = pathPart.slice('/cues/'.length);
      if (!slug && !rest.includes('/')) {
        slug = rest;
      }
    } else if (pathPart.startsWith('/sbi/')) {
      hasSbi = true;
      const rest = pathPart.slice('/sbi/'.length);
      if (!slug && !rest.includes('/')) {
        slug = rest;
      }
    } else if (pathPart.startsWith('/extras/')) {
      hasExtras = true;
    } else if (pathPart.startsWith('/decrypted/')) {
      hasDecrypted = true;
    } else if (pathPart.startsWith('/bios/')) {
      biosSlugs.add(pathPart.slice('/bios/'.length));
    }
  }

  if (!slug || seen.has(slug)) {
    continue;
  }
  seen.add(slug);
  systems.push({
    name,
    slug,
    hasCues,
    hasSbi,
    hasExtras,
    hasDecrypted
  });
}

// BIOS DATs have a table of their own; match them to their system by slug.
for (const system of systems) {
  system.hasBios = biosSlugs.has(system.slug);
}

fs.mkdirSync(path.dirname(outPath), { recursive: true });
fs.writeFileSync(outPath, `${JSON.stringify(systems, null, 2)}\n`, 'utf8');
console.log(`Wrote ${systems.length} systems to ${outPath}`);
