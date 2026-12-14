import { defineConfig } from 'astro/config';
import { copyFileSync, mkdirSync, readFileSync, existsSync, statSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { pads } from './pads.mjs';

const root = new URL('../', import.meta.url);
const version = readFileSync(new URL('Cargo.toml', root), 'utf8').match(/^version\s*=\s*"([^"]+)"/m)[1];
const archive = `SLKTR-${version}-win-x64.zip`;
const zip = new URL('dist/' + archive, root);
const available = process.env.SITE_PREVIEW !== '1' && existsSync(zip);
const size = available ? Math.round(statSync(zip).size / 1048576) + ' MB' : '';
const files = new URL(`target/site-public/${version}/${available ? 'release' : 'preview'}/assets/`, root);
mkdirSync(files, { recursive: true });

function publish(source, name) {
  copyFileSync(new URL(source, root), new URL(name, files));
}

pads.forEach(([, sample], i) => publish(`assets/presets/${sample}.flac`, `pad-${i}.flac`));
publish('assets/presets/CREDITS.txt', 'credits.txt');
publish('assets/slktr-icon.png', 'icon.png');
publish('assets/fonts/OpenMono-OFL.txt', 'OpenMono-OFL.txt');
publish('web/SLKTR-press-kit.zip', 'SLKTR-press-kit.zip');
for (const prefix of ['', 'roots-', 'rasta-', 'preamp-']) {
  for (const layout of ['slktr', 'one-deck']) {
    publish(`docs/screenshots/${prefix}${layout}.png`, `${prefix}${layout}.png`);
  }
}
for (const prefix of ['', 'roots-']) {
  for (const name of ['sampler', 'editor', 'isolator', 'master', 'echo', 'reverb', 'filter', 'siren', 'punch', 'midi-deck', 'midi-mapped', 'midi-knob', 'midi-slider']) {
    publish(`docs/screenshots/${prefix}${name}.png`, `${prefix}${name}.png`);
  }
}

if (available) {
  const checksum = createHash('sha256').update(readFileSync(zip)).digest('hex');
  const manifest = readFileSync(new URL('dist/SHA256SUMS.txt', root), 'utf8');
  if (manifest.trim() !== checksum + '  ' + archive) throw Error('Windows package checksum mismatch');
  publish('dist/' + archive, archive);
  publish('dist/SHA256SUMS.txt', 'SHA256SUMS.txt');
}

export default defineConfig({
  site: 'https://slktr.app',
  outDir: '../dist/site',
  publicDir: fileURLToPath(files),
  vite: {
    define: {
      'import.meta.env.APP_VERSION': JSON.stringify(version),
      'import.meta.env.APP_DOWNLOAD': JSON.stringify(available ? '/' + archive : ''),
      'import.meta.env.APP_SIZE': JSON.stringify(size),
    },
  },
});
