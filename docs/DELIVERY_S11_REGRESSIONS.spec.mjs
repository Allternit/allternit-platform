// Authored for train/browser review; not executed in the S11 coding session.
import { test, expect } from '@playwright/test';
import { pathToFileURL, fileURLToPath } from 'node:url';
const fixture = pathToFileURL(fileURLToPath(new URL('./DELIVERY_S11_PREVIEW.html', import.meta.url))).href;
test.use({ timezoneId: 'Pacific/Kiritimati', launchOptions: { args: ['--disable-features=MacAppCodeSignClone'] } });
async function open(page) { await page.goto(fixture); const app = page.frameLocator('#app'); await expect(app.getByRole('button', { name: 'New manual order', exact: true })).toBeVisible(); return app; }
test('Friday selection asks for Monday in the workspace timezone and labels incomplete booked load', async ({ page }) => {
  const app = await open(page);
  await app.getByRole('button', { name: 'Week', exact: true }).click();
  await app.getByLabel('Workspace date', { exact: true }).fill('2026-12-11');
  await expect(app.getByRole('heading', { name: '2026-12-07', exact: true })).toBeVisible();
  await expect(app.getByText(/at least 6 \/ 30 booked delivery units/).first()).toBeVisible();
  const calls = await page.evaluate(() => window.__S11FixtureCalls);
  expect(calls.filter(c => c.name === 'delivery_week').at(-1).args.start).toBe('2026-12-07');
});
test('drivers see route actions and own review but no operational editor or sender enrollment', async ({ page }) => {
  await open(page); await page.locator('#role').selectOption('driver'); const app = page.frameLocator('#app');
  await expect(app.getByRole('button', { name: 'Today', exact: true })).toBeVisible();
  await expect(app.getByRole('button', { name: 'Inbox', exact: true })).toHaveCount(0);
  await expect(app.getByRole('button', { name: 'Settings', exact: true })).toHaveCount(0);
  await expect(app.getByRole('button', { name: 'Start route', exact: true })).toBeVisible();
  await expect(app.getByRole('button', { name: 'Save drivers', exact: true })).toHaveCount(0);
});
test('save-action opens exact real hold review and never approves without another explicit tap', async ({ page }) => {
  const app = await open(page);
  await app.getByRole('button', { name: /EXAMPLE-01.*draft/ }).click();
  await app.getByRole('button', { name: 'Confirm received', exact: true }).click();
  await expect(app.getByRole('dialog')).toBeVisible();
  await expect(app.getByText('To: +16125550100').first()).toBeVisible();
  expect((await page.evaluate(() => window.__S11FixtureCalls)).some(c => c.name === 'delivery_approve_texts')).toBe(false);
  await app.getByRole('button', { name: 'Later — keep action saved', exact: true }).click();
  await expect(app.getByText(/received · revision/)).toBeVisible();
});
test('nonexistent and ambiguous workspace DST booking times never reach the save tool', async ({ page }) => {
  const app = await open(page); await app.getByRole('button', { name: /EXAMPLE-02.*booked/ }).click();
  await app.getByRole('button', { name: 'Book window', exact: true }).click();
  const dialog = app.getByRole('dialog'); await dialog.getByLabel('Truck', { exact: true }).selectOption('dlt_fixture');
  for (const [date, start, error] of [['2026-03-08', '02:30', 'does not exist'], ['2026-11-01', '01:30', 'ambiguous']]) {
    await dialog.getByLabel('Workspace date', { exact: true }).fill(date);
    await dialog.getByLabel('Start time', { exact: true }).fill(start);
    await dialog.getByLabel('End time', { exact: true }).fill('04:30');
    await dialog.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(app.locator('#notice')).toContainText(error);
  }
  expect((await page.evaluate(() => window.__S11FixtureCalls)).filter(c => c.name === 'delivery_transition')).toHaveLength(0);
});
test('loading list includes quantity and descriptions joined from stop items', async ({ page }) => {
  const app = await open(page); await app.getByRole('button', { name: 'Truck load', exact: true }).click();
  await expect(app.getByText('1 × Sofa').first()).toBeVisible();
  await expect(app.getByText('1 × Old sofa').first()).toBeVisible();
  await expect(app.getByText(/Load incomplete/)).toBeVisible();
});
