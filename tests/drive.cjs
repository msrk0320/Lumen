// Drive Lumen's WebView2 over CDP for testing. Usage:
//   node drive.cjs <port> <window: main|quick> <cmd> [args...]
//   cmds: shot <file> | eval <js> | click <selector> | type <selector> <text> | press <key> | wait <ms>
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core');

(async () => {
  const [port, win, cmd, ...args] = process.argv.slice(2);
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  let page;
  for (const ctx of browser.contexts()) {
    for (const p of ctx.pages()) {
      const label = await p.evaluate(() => window.__TAURI_INTERNALS__?.metadata?.currentWindow?.label).catch(() => null);
      if (label === win) page = p;
    }
  }
  if (!page) throw new Error(`no page for window ${win}`);
  switch (cmd) {
    case 'shot':
      await page.screenshot({ path: args[0] });
      console.log('saved', args[0]);
      break;
    case 'eval':
      console.log(JSON.stringify(await page.evaluate(args[0]), null, 1));
      break;
    case 'click':
      await page.click(args[0], { timeout: 5000 });
      console.log('clicked');
      break;
    case 'type':
      await page.fill(args[0], args[1], { timeout: 5000 });
      console.log('typed');
      break;
    case 'press':
      await page.keyboard.press(args[0]);
      console.log('pressed');
      break;
    case 'wait':
      await page.waitForTimeout(Number(args[0]));
      break;
    default:
      throw new Error('unknown cmd ' + cmd);
  }
  // Leave the app running: only drop the CDP connection.
  process.exit(0);
})().catch((e) => {
  console.error(String(e));
  process.exit(1);
});
