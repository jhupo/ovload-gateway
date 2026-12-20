import { expect, test } from 'vitest'
import {
  applyAlipayMode,
  createPaymentDraft,
  effectiveAlipayMode,
  normalizePaymentDraft,
  paymentErrors,
  readPaymentDraft,
} from './draft'

test.each(['qrcode', 'redirect'] as const)(
  'updates both Alipay flags when the administrator selects %s',
  (alipayMode) => {
    const forceQr = alipayMode === 'qrcode'
    const mobileDeepLink = alipayMode === 'redirect'
    const saved = readPaymentDraft({
      alipayMode: forceQr ? 'redirect' : 'qrcode',
      alipaySellerId: '5678',
      forceQr: !forceQr,
      mobileDeepLink: !mobileDeepLink,
    })
    expect(
      normalizePaymentDraft(applyAlipayMode(saved, alipayMode))
    ).toMatchObject({
      alipayMode,
      alipaySellerId: '5678',
      forceQr,
      mobileDeepLink,
    })
  }
)

test('disables legacy simulation on save and validates enabled providers', () => {
  const legacy = readPaymentDraft({ simulation: true })
  expect(normalizePaymentDraft(legacy).simulation).toBe(false)
  expect(paymentErrors({ ...legacy, enabled: true }, {}, {})).toMatchObject({
    alipayAppId: 'invalidAlipayId',
    alipaySellerId: 'invalidAlipayId',
    privateKey: 'missingSecret',
    publicKey: 'missingSecret',
  })
  expect(paymentErrors({ ...legacy, wechatEnabled: true }, {}, {})).toMatchObject({
    wechatAppId: 'invalidWechatField',
    wechatMchId: 'invalidWechatField',
    wechatPrivateKey: 'missingSecret',
    wechatPublicKey: 'missingSecret',
    wechatApiV3Key: 'missingSecret',
  })
})

test.each([
  ['qrcode', false, false, 'qrcode'],
  ['qrcode', false, true, 'redirect'],
  ['redirect', true, true, 'qrcode'],
  ['redirect', false, false, 'redirect'],
] as const)(
  'preserves saved Alipay fields for %s, forceQr=%s, mobileDeepLink=%s on amount edits',
  (alipayMode, forceQr, mobileDeepLink, effectiveMode) => {
    const draft = readPaymentDraft({
      alipayMode,
      forceQr,
      mobileDeepLink,
    })
    expect(effectiveAlipayMode(draft)).toBe(effectiveMode)
    expect(normalizePaymentDraft({ ...draft, minAmount: '2' })).toMatchObject({
      minAmount: '2',
      alipayMode,
      forceQr,
      mobileDeepLink,
    })
  }
)
