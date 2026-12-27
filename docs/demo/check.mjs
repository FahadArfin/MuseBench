import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_PATH || 'playwright');
const browser = await chromium.launch({
  executablePath: process.env.CHROME_PATH,
  headless: true,
});
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', req => { if (!req.url().startsWith('file:')) errors.push(req.url()); });
  const capture = async slug => {
    if (process.env.DEMO_CAPTURE) await page.screenshot({ path: process.env.DEMO_CAPTURE + '/' + slug + '.png' });
  };
  const fits = async () => {
    const {width,height} = await page.evaluate(() => ({
      width: document.documentElement.scrollWidth,
      height: document.documentElement.scrollHeight
    }));
    assert.ok(width <= page.viewportSize().width, 'Horizontal overflow ' + width);
    if (page.viewportSize().width >= 1000) assert.ok(height <= page.viewportSize().height + 1, 'Vertical overflow ' + height);
  };
  await page.goto(new URL('./index.html', import.meta.url).href);
  await page.keyboard.press('n');
  assert.match(await page.locator('#notes').innerText(), /Opening/);
  await page.keyboard.press('Escape');
  assert.ok(await page.locator('#notes').isHidden());
  for (let i = 1; i <= 4; i++) {
    assert.equal(await page.locator('#position').innerText(), i + ' / 4');
    await page.waitForTimeout(350);
    await capture('slide' + i);
    await fits();
    if (i === 3) {
      const sample = page.frameLocator('iframe');
      assert.ok(await sample.locator('#review').isDisabled());
      await sample.getByRole('button', { name: 'Add one Butter croissant' }).click();
      await sample.getByRole('button', { name: 'Add one Butter croissant' }).click();
      await sample.getByRole('button', { name: 'Add one Country loaf' }).click();
      await sample.locator('#review').click();
      assert.match(await sample.locator('#receipt').innerText(), /\$18\.00/);
      await sample.locator('#edit').click();
      await sample.getByRole('button', { name: 'Remove one Butter croissant' }).click();
      assert.equal(await sample.locator('#total').innerText(), '$13.50');
      await sample.locator('#review').click();
      await sample.locator('#reset').click();
      assert.ok(await sample.locator('#review').isDisabled());
      await page.locator('#next').click();
    } else if (i !== 4) await page.keyboard.press('ArrowRight');
  }
  await page.keyboard.press('Home');
  assert.equal(await page.locator('#position').innerText(), '1 / 4');
  await page.setViewportSize({width: 375,height: 800});
  for (let i = 1; i <= 4; i++) {
    await fits();
    await page.keyboard.press('ArrowRight');
  }
  await page.goto(new URL('./bakery/index.html', import.meta.url).href);
  for (const [width, height] of [[1440, 900], [320, 620], [390,844]]) {
    await page.setViewportSize({width, height});
    await fits();
    await capture('bakery' + width);
  }
  assert.deepEqual(errors, []);
  console.log('Verified slide controls, notes, mobile layout, editable sample order and offline behavior.');
} finally {
  await browser.close();
}
