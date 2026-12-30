// Renders the app's icons and splash screen from branding/. Run: node tools/icons.js
const fs = require("fs");
const path = require("path");
const { chromium } = require("playwright");

const branding = path.join(__dirname, "../../branding");
const out = path.join(__dirname, "../ipk");
const svg = (name) => "data:image/svg+xml;base64," + fs.readFileSync(path.join(branding, name)).toString("base64");

(async () => {
  const browser = await chromium.launch();
  const render = async (file, width, height, body, transparent) => {
    const page = await browser.newPage({ viewport: { width, height } });
    await page.setContent(`<body style="margin:0;height:100vh;display:grid;place-items:center">${body}</body>`);
    await page.screenshot({ path: path.join(out, file), omitBackground: transparent });
    await page.close();
  };
  const icon = `<img src="${svg("tellycine-icon-rounded.svg")}" style="width:100vw;height:100vh">`;
  await render("icon.png", 80, 80, icon, true);
  await render("icon-large.png", 130, 130, icon, true);
  const splash = `<style>body{background:#120D0A}</style><img src="${svg("tellycine-logo-dark.svg")}" style="width:560px">`;
  await render("splash.png", 1920, 1080, splash, false);
  await browser.close();
})();
