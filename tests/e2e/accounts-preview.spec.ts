import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockManagementDirectory } from './management-directory-fixture'

test('refreshes the account directory as soon as an upstream test rejects the token', async ({ page }) => {
  await mockManagementDirectory(page, 'zh')
  await page.route('**/api/admin/accounts/connection-test/models', route => route.fulfill({
    json: { code: 200, data: { models: [{ id: 'fixture', label: 'Fixture', kind: 'text' }] } },
  }))
  await page.route('**/api/admin/accounts/connection-test', route => route.fulfill({
    contentType: 'text/event-stream',
    body: 'data: {"type":"error","error":"token_revoked","upstreamStatus":401}\n\n',
  }))
  await page.goto('/accounts')
  await page.locator('[data-account-actions="account-1"]').filter({ visible: true }).click()
  await page.getByRole('menuitem', { name: '连接测试', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: '测试账号连接' })
  const refresh = page.waitForRequest(request => new URL(request.url()).pathname === '/api/admin/accounts', { timeout: 5000 })
  await dialog.getByRole('button', { name: '开始测试' }).click()
  await expect(dialog.getByRole('log')).toContainText('HTTP 401')
  await refresh
  await expect(dialog).toBeVisible()
})

for (const mobile of [false, true]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`upstream accounts ${mobile ? 'mobile' : 'desktop'} ${theme}`, async ({ page }, testInfo) => {
      await page.setViewportSize(mobile ? { width: 390, height: 844 } : { width: 1440, height: 900 })
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' })
      const commands = await mockManagementDirectory(page, 'zh')
      const errors: string[] = []
      page.on('pageerror', error => errors.push(error.message))
      const shot = async (state: string) => {
        await page.screenshot({ path: testInfo.outputPath(`${state}.png`), animations: 'disabled' })
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
      }

      await page.goto('/accounts')
      await expect(page.getByRole('heading', { name: '账号管理', exact: true })).toBeVisible()
      await expect(page.getByText('Alice', { exact: true }).filter({ visible: true })).toBeVisible()
      await shot('accounts')

      const add = page.getByRole('button', { name: '添加账号', exact: true })
      await add.click()
      const editor = page.getByRole('dialog', { name: '添加账号', exact: true })
      const accountName = editor.getByRole('textbox', { name: '账号', exact: true })
      const next = editor.getByRole('button', { name: '下一步', exact: true })
      const capacity = editor.getByRole('spinbutton', { name: '并发上限', exact: true })
      await expect(editor.getByRole('tablist', { name: '接入方式' })).toBeVisible()
      await accountName.fill('Authorization fixture')
      await capacity.fill('0')
      await next.click()
      await expect(capacity).toHaveAttribute('aria-invalid', 'true')
      await capacity.fill('16')
      const groups = editor.getByRole('combobox', { name: '分组', exact: true })
      await groups.click()
      await page.getByRole('option', { name: 'Codex Team', exact: true }).click()
      await page.getByRole('option', { name: 'Codex Team 3', exact: true }).click()
      await page.keyboard.press('Escape')
      await expect(groups).toContainText('Codex Team, Codex Team 3')
      await next.click()
      await expect(editor.getByLabel('授权链接', { exact: true })).toHaveValue('https://auth.example.invalid/authorize?state=fixture')
      await expect(editor.getByRole('link', { name: '打开授权页面', exact: true })).toHaveAttribute('target', '_blank')
      await expect(editor.getByRole('button', { name: '复制链接', exact: true })).toBeVisible()
      const complete = editor.getByRole('button', { name: '完成授权', exact: true })
      await complete.click()
      await expect(editor.getByLabel('授权回调', { exact: true })).toHaveAttribute('aria-invalid', 'true')
      await shot('authorization')
      await editor.getByRole('button', { name: '上一步', exact: true }).click()
      await expect(accountName).toHaveValue('Authorization fixture')
      await expect(capacity).toHaveValue('16')
      await expect(groups).toContainText('Codex Team 3')
      await editor.getByRole('tab', { name: 'API Key', exact: true }).click()
      await expect(editor.getByLabel('Base URL', { exact: true })).toBeVisible()
      await expect(editor.locator('#account-apiKey')).toBeVisible()
      await page.keyboard.press('Escape')
      await page.getByRole('alertdialog').getByRole('button', { name: '继续', exact: true }).click()
      await expect(editor).toHaveCount(0)

      const bob = page.locator('[data-account-actions="account-2"]').filter({ visible: true })
      await bob.click()
      await page.getByRole('menuitem', { name: '编辑账号', exact: true }).click()
      const edit = page.getByRole('dialog', { name: /编辑账号/ })
      const name = edit.getByRole('textbox', { name: '账号', exact: true })
      await name.fill('')
      await edit.getByRole('button', { name: '保存', exact: true }).click()
      await expect(name).toHaveAttribute('aria-invalid', 'true')
      await name.fill('Updated Bob')
      await edit.getByRole('button', { name: '保存', exact: true }).click()
      await expect(edit).toHaveCount(0)
      await expect(page.getByText('Updated Bob', { exact: true }).filter({ visible: true })).toBeVisible()
      await bob.click()
      await page.getByRole('menuitem', { name: '停用', exact: true }).click()
      await expect.poll(() => commands.some(command => command.path.endsWith('/update') && command.body.enabled === false)).toBe(true)
      await bob.click()
      await page.getByRole('menuitem', { name: '删除账号', exact: true }).click()
      await page.getByRole('alertdialog', { name: '删除账号', exact: true })
        .getByRole('button', { name: '继续', exact: true }).click()
      await expect(bob).toHaveCount(0)
      expect(commands).toEqual([
        { path: '/api/admin/accounts/oauth/start', body: expect.objectContaining({ provider: 'openai', name: 'Authorization fixture' }) },
        { path: '/api/admin/accounts/update', body: expect.objectContaining({ accountId: 'account-2', name: 'Updated Bob' }) },
        { path: '/api/admin/accounts/update', body: expect.objectContaining({ accountId: 'account-2', enabled: false }) },
        { path: '/api/admin/accounts/delete', body: expect.objectContaining({ accountIds: ['account-2'] }) },
      ])

      const alice = page.locator('[data-account-actions="account-1"]').filter({ visible: true })
      await alice.click()
      await page.getByRole('menuitem', { name: '用量详情', exact: true }).click()
      await expect(page.getByRole('dialog', { name: '用量详情', exact: true })).toBeVisible()
      await page.keyboard.press('Escape')
      await expect(alice).toBeFocused()
      await page.locator('[data-account-actions="account-4"]').filter({ visible: true }).click()
      await expect(page.getByRole('menuitem', { name: '额度重置', exact: true })).toHaveCount(0)
      await page.keyboard.press('Escape')

      await page.getByRole('button', { name: '下一页', exact: true }).click()
      await expect(page.getByText('Upstream 12', { exact: true }).filter({ visible: true })).toBeVisible()
      const search = page.getByRole('textbox', { name: '搜索名称或邮箱', exact: true })
      await search.fill('missing')
      await expect(page.getByText('暂无记录', { exact: true }).filter({ visible: true })).toBeVisible()
      await shot('empty')
      await search.fill('')
      await page.getByRole('button', { name: /^平台/ }).click()
      await page.getByRole('option', { name: 'Grok', exact: true }).click()
      await expect(page.getByText('Grok Service', { exact: true }).filter({ visible: true })).toBeVisible()
      await expect(alice).toHaveCount(0)
      expect(errors).toEqual([])
    })
  }
}
