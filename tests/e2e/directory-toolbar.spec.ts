import { expect, test } from '../../web/node_modules/@playwright/test'
import { mockManagementDirectory } from './management-directory-fixture'

const directories = [
  { path: '/accounts', filter: 'Platform', option: 'Grok', selected: 'Grok Service', hidden: 'Alice', query: /provider=xai/ },
  { path: '/groups', filter: 'Platform', option: 'Gemini', selected: 'Antigravity Studio', hidden: 'OpenAI Standard', query: /platform=/ },
  { path: '/users', filter: 'Status', option: 'Disabled', selected: 'nina.li', hidden: 'lin.zhou', query: /status=/ },
]

for (const directory of directories) {
  test(`${directory.path} applies shared filters and restores them after reload`, async ({ page }) => {
    await mockManagementDirectory(page)
    await page.goto(directory.path)
    const trigger = page.getByRole('button', { name: new RegExp(`^${directory.filter}`) })
    const table = page.getByRole('table')
    await expect(trigger).toBeVisible()
    expect((await trigger.boundingBox())!.height).toBe(32)
    await expect(page.getByRole('button', { name: 'View', exact: true })).toBeVisible()
    await expect(page.getByRole('combobox', { name: directory.filter, exact: true })).toHaveCount(0)
    await trigger.click()
    await page.getByRole('option', { name: directory.option, exact: true }).click()
    await page.keyboard.press('Escape')
    await expect(trigger).toContainText(directory.option)
    await expect(trigger).toBeFocused()
    await expect(table.getByText(directory.selected, { exact: true })).toBeVisible()
    await expect(table.getByText(directory.hidden, { exact: true })).toHaveCount(0)
    await expect(page).toHaveURL(directory.query)
    await page.reload()
    await expect(trigger).toContainText(directory.option)
    await expect(table.getByText(directory.selected, { exact: true })).toBeVisible()
    await trigger.click()
    await page.getByRole('option', { name: 'Clear filters', exact: true }).click()
    await expect(trigger).not.toContainText(directory.option)
    await expect(page.getByRole('combobox', { name: 'Rows per page', exact: true })).toBeVisible()
    await page.setViewportSize({ width: 390, height: 844 })
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
  })
}
