import { expect, test, type Page } from '../../web/node_modules/@playwright/test'
import { mockManagementDirectory } from './management-directory-fixture'
import { mockIntegration } from './settings-api-fixture'
import { mockWorkspaceSession } from './workspace-fixture'

async function prepare(page: Page, locale: 'zh' | 'en' = 'en') {
  await mockManagementDirectory(page, locale)
  await mockIntegration(page, 'mail', {
    smtpHost: 'mail.example.invalid', smtpPort: '587', smtpUsername: '', smtpUseTls: true,
    senderEmail: 'sender@example.invalid', senderName: '', templates: {},
  })
  const writes: unknown[] = []
  await page.route('**/api/admin/v1/engagement', route => {
    const body = route.request().postDataJSON()
    const command = body.command
    if (command?.action === 'list') return route.fulfill({ json: { total: 1, items: [
      { id: 'fixture', subject: 'December news', scope: 'all', sent: 22, total: 23, failed: 1, skipped: 0, status: 'failed', scheduled_at: '2026-12-01T14:30:00Z' },
    ] } })
    if (command?.action === 'count') return route.fulfill({ json: { available: true, total: command.audience.ids?.length ?? 23 } })
    if (command?.action === 'search') return route.fulfill({ json: [{id:'user-1', name:'Alice', email:'alice@example.invalid'}] })
    if (command?.action === 'detail') return route.fulfill({json:{subject:'December news', body:'Welcome', audience:{kind:'all'},total:1,items:[{id:'1',email:'alice@example.invalid',status:'failed',attempts:12,failure:'transport'}]}})
    writes.push(body)
    return route.fulfill({ json: {id:'fixture'} })
  })
  return writes
}

for (const mobile of [false,true]) {
  test(`bulk email confirms only the final audience ${mobile?'mobile':'desktop'}`,async ({page},info)=>{
    await page.setViewportSize(mobile?{width:375,height:812}:{width:1440,height:900})
    await page.emulateMedia({colorScheme:mobile?'dark':'light',reducedMotion:'reduce'})
    const writes=await prepare(page,mobile?'zh':'en')
    await page.goto('/mail-settings')
    await page.getByRole('tab',{name:mobile?'邮件群发':'Bulk email'}).click()
    await expect(page.getByText('December news').first()).toBeVisible()
    await page.evaluate(async () => { await Promise.all(document.getAnimations().filter(a => a.effect?.getComputedTiming().iterations !== Infinity).map(a => a.finished.catch(() => {}))) })
    await page.screenshot({path:info.outputPath('records.png')})
    await page.getByText('December news').first().click()
    await expect(page.getByRole('dialog')).toContainText('alice@example.invalid')
    await page.keyboard.press('Escape')
    await page.getByRole('button',{name:mobile?'新建邮件':'New email'}).click()
    const dialog=page.getByRole('dialog')
    await dialog.getByText(/Alice ·/).click()
    await dialog.locator('#mail-subject').fill('December news')
    await dialog.locator('textarea').fill('Welcome ')
    await dialog.getByRole('button',{name:mobile?'姓名':'Name',exact:true}).click()
    await expect(dialog.locator('textarea')).toHaveValue('Welcome {{recipient_name}}')
    await dialog.getByText(mobile?'全体用户':'All users',{exact:true}).click()
    const send=dialog.getByRole('button',{name:mobile?'立即发送':'Send now',exact:true})
    await expect(send).toBeEnabled()
    await expect(send).toBeInViewport()
    expect(await dialog.evaluate(d=>d.scrollWidth<=d.clientWidth && d.getBoundingClientRect().right<=innerWidth)).toBeTruthy()
    await page.screenshot({path:info.outputPath('editor.png')})
    await send.click()
    await expect(page.getByRole('alertdialog')).toContainText('23')
    expect(writes).toHaveLength(0)
    await page.getByRole('alertdialog').getByRole('button',{name:mobile?'立即发送':'Send now'}).click()
    await expect(dialog).toHaveCount(0)
    expect(writes).toMatchObject([{op:'mail',command:{action:'create',audience:{kind:'all'},expected:23,content:{subject:'December news',body:'Welcome {{recipient_name}}'}}}])
  })
  test(`user email quick actions ${mobile?'mobile':'desktop'}`,async ({page})=>{
    await page.setViewportSize(mobile?{width:390,height:844}:{width:1366,height:768})
    await prepare(page)
    await page.goto('/users')
    const first=page.getByTestId('user-row').first()
    await first.getByRole('button',{name:'Actions for lin.zhou'}).click()
    await page.getByRole('menuitem',{name:'Send email'}).click()
    await expect(page.getByRole('dialog')).toContainText('lin.zhou@example.com')
    await page.keyboard.press('Escape')
    await first.getByRole('checkbox').click()
    await page.getByRole('button',{name:'Send email',exact:true}).click()
    await expect(page.getByRole('dialog')).toContainText('lin.zhou@example.com')
  })
}

test('published announcement requires confirmation before queuing mail',async ({page})=>{
  const writes=await prepare(page)
  await page.route('**/api/admin/v1/engagement/announcements',route=>route.fulfill({json:[]}))
  await page.goto('/announcements')
  await page.getByRole('button',{name:'Create announcement'}).click()
  await page.locator('#announcement-title').fill('News')
  await page.locator('#announcement-content').fill('Welcome')
  await page.locator('#announcement-status').click()
  await page.getByRole('option',{name:'Published'}).click()
  await page.getByText('Send by email when published').click()
  await page.getByRole('button',{name:'Save',exact:true}).click()
  await expect(page.getByRole('alertdialog')).toContainText('23')
  expect(writes).toHaveLength(0)
  await page.getByRole('alertdialog').getByRole('button').last().click()
  await expect.poll(()=>writes.length).toBe(1)
  expect(writes[0]).toMatchObject({op:'save_announcement',document:{mailCount:23,syncMail:true,status:'published'}})
})

test('customer can opt out from the email footer destination',async ({page})=>{
  await mockWorkspaceSession(page,'customer')
  let enabled=true
  await page.route('**/api/v1/engagement/mail-preference',route=>route.fulfill({json:{enabled}}))
  await page.route('**/api/v1/engagement',route=>{
    const body=route.request().postDataJSON()
    if(body.op==='mail_preference')enabled=body.enabled
    return route.fulfill({json:{enabled}})
  })
  await page.goto('/user/settings#mail-preference')
  const preference=page.locator('#mail-subscription')
  await expect(preference).toBeChecked()
  await preference.click()
  await expect(preference).not.toBeChecked()
  expect(enabled).toBe(false)
})
test('group selection, message preview and test mail stay independent from the queue', async ({page})=>{
  await page.setViewportSize({width:360,height:740})
  const writes=await prepare(page)
  const tests:unknown[]=[]
  await page.route('**/api/admin/v1/settings/mail/test',route=>{
    tests.push(route.request().postDataJSON())
    return route.fulfill({json:{ok:true}})
  })
  await page.goto('/mail-settings')
  await page.getByRole('tab',{name:'Bulk email'}).click()
  await page.getByRole('button',{name:'New email'}).click()
  const dialog=page.getByRole('dialog')
  await dialog.getByText('Groups',{exact:true}).click()
  await dialog.getByText('OpenAI Standard',{exact:true}).first().click()
  await dialog.getByText('Codex Team',{exact:true}).first().click()
  await dialog.locator('#mail-subject').fill('Update')
  await dialog.locator('textarea').fill('Welcome {{recipient_name}}')
  await dialog.getByRole('tab',{name:'Preview'}).click()
  await expect(dialog).toContainText('Welcome Demo user')
  await dialog.getByLabel('Test email address').fill('demo@example.invalid')
  await dialog.getByRole('button',{name:'Send test email'}).click()
  await expect.poll(()=>tests.length).toBe(1)
  expect(writes).toHaveLength(0)
  await dialog.getByText('Schedule',{exact:true}).click()
  await expect(dialog.locator('#mail-schedule')).toBeVisible()
  await expect(dialog.getByRole('button',{name:'Schedule',exact:true})).toBeDisabled()
  await dialog.locator('[role=checkbox]').last().click()
  await dialog.getByRole('button',{name:'Send now'}).click()
  await expect.poll(()=>writes.length).toBe(1)
  expect(writes[0]).toMatchObject({command:{expected:2,audience:{kind:'groups',ids:['group-1','group-2']}}})
})

test('an unavailable sender blocks a broadcast before confirmation',async ({page})=>{
  const writes=await prepare(page)
  await page.route('**/api/admin/v1/engagement',route=>route.request().postDataJSON().command?.action==='count'?route.fulfill({json:{available:false,total:42}}):route.fallback())
  await page.goto('/mail-settings')
  await page.getByRole('tab',{name:'Bulk email'}).click()
  await page.getByRole('button',{name:'New email'}).click()
  const dialog=page.getByRole('dialog')
  await dialog.getByText('All users',{exact:true}).click()
  await dialog.locator('#mail-subject').fill('News')
  await dialog.locator('textarea').fill('Welcome')
  await expect(page.locator('[data-sonner-toast][data-type="error"]:not([data-removed="true"])')).toContainText('Configure')
  await expect(dialog.getByRole('button',{name:'Send now'})).toBeDisabled()
  expect(writes).toHaveLength(0)
})

test('retrying a failed recipient count keeps the dialog and its draft open', async ({ page }) => {
  const writes = await prepare(page)
  let attempts = 0
  await page.route('**/api/admin/v1/engagement', route => {
    if (route.request().postDataJSON().command?.action === 'count' && ++attempts === 1) {
      return route.fulfill({ status: 503, json: { message: 'Unavailable' } })
    }
    return route.fallback()
  })
  await page.goto('/mail-settings')
  await page.getByRole('tab', { name: 'Bulk email' }).click()
  await page.getByRole('button', { name: 'New email' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#mail-subject').fill('News')
  await dialog.locator('textarea').fill('Welcome')
  await dialog.getByText('All users', { exact: true }).click()
  const send = dialog.getByRole('button', { name: 'Send now' })
  await expect(send).toBeDisabled()
  await page.locator('[data-sonner-toast][data-type="error"] [data-action]').click()
  await expect(send).toBeEnabled()
  await expect(dialog.locator('#mail-subject')).toHaveValue('News')
  await expect(dialog.locator('textarea')).toHaveValue('Welcome')
  expect(attempts).toBe(2)
  expect(writes).toHaveLength(0)
})
