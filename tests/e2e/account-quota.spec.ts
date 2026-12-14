import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockManagementDirectory } from './management-directory-fixture'

for (const mobile of [false, true]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`quota windows ${mobile ? 'mobile' : 'desktop'} ${theme}`, async ({ page }, testInfo) => {
      await page.setViewportSize(mobile ? { width: 390, height: 844 } : { width: 1440, height: 900 })
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' })
      const commands = await mockManagementDirectory(page, 'zh')
      const errors: string[] = []
      page.on('pageerror', error => errors.push(error.message))
      await page.goto('/accounts')
      const quota = page.getByRole('button', { name: '通用额度', exact: true }).filter({ visible: true })
      await expect(quota.getByRole('progressbar', { name: '5 小时额度' })).toHaveAttribute('aria-valuenow', '24')
      await expect(quota.getByRole('progressbar', { name: '周额度' })).toHaveAttribute('aria-valuenow', '42')
      await quota.press('Enter')
      const popover = page.getByRole('dialog', { name: '通用额度', exact: true })
      await expect(popover.getByRole('progressbar', { name: /5 小时/ })).toHaveAttribute('aria-valuenow', '24')
      await expect(popover.getByRole('progressbar', { name: /周额度/ })).toHaveAttribute('aria-valuenow', '42')
      await expect(popover.getByText('重置时间', { exact: true })).toHaveCount(2)
      await page.screenshot({ path: testInfo.outputPath('quota.png'), animations: 'disabled' })
      await page.keyboard.press('Escape')
      await expect(popover).toHaveCount(0)

      const groups = page.getByRole('button', { name: '查看 Alice 的全部 6 个分组', exact: true }).filter({ visible: true })
      await groups.click()
      const list = page.getByRole('list', { name: '分组', exact: true })
      await expect(list.getByRole('listitem')).toHaveCount(6)
      await page.keyboard.press('Escape')
      await expect(groups).toBeFocused()

      const actions = page.locator('[data-account-actions="account-1"]').filter({ visible: true })
      await actions.click()
      await page.getByRole('menuitem', { name: '额度重置', exact: true }).click()
      const reset = page.getByRole('dialog', { name: '额度重置', exact: true })
      await expect(reset.getByText('可用 4 次', { exact: true })).toBeVisible()
      await expect(reset.getByRole('button', { name: '使用重置', exact: true }).first()).toBeDisabled()
      await page.screenshot({ path: testInfo.outputPath('reset.png'), animations: 'disabled' })
      await page.keyboard.press('Escape')
      await expect(actions).toBeFocused()
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
      expect(commands).toEqual([])
      expect(errors).toEqual([])
    })
  }
}
