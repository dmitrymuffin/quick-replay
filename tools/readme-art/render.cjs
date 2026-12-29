// Рисует картинки для README: node render.cjs <папка вывода>
const { execFileSync } = require('child_process');
const path = require('path');
const fs = require('fs');
const os = require('os');
const chrome = 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const out = path.resolve(process.argv[2]);
fs.mkdirSync(out, { recursive: true });
const page = 'file:///' + path.join(__dirname, 'cards.html').replace(/\\/g, '/');
const list = [
  ['banner', 1672, 560, true], ['row1', 1672, 724, true], ['row2', 1672, 424, true], ['row3', 1672, 360, true], ['download', 660, 104, true], ['social', 1280, 640, false],
];
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'qr-art-'));
for (const [card, w, h, both] of list) {
  for (const lang of both ? ['en', 'ru'] : ['en']) {
    const file = path.join(out, card + (lang === 'ru' ? '.ru' : '') + '.png');
    execFileSync(chrome, ['--headless=new', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1',
      '--default-background-color=00000000', '--allow-file-access-from-files', '--virtual-time-budget=3000',
      '--user-data-dir=' + profile, `--window-size=${w},${h}`, '--screenshot=' + file, `${page}?card=${card}&lang=${lang}`], { stdio: 'ignore' });
    console.log(path.basename(file), fs.statSync(file).size);
  }
}
fs.rmSync(profile, { recursive: true, force: true });
