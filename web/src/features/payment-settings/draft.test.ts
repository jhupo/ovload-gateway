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

test('requires an existing seller ID only for live Alipay', () => {
  const draft = { ...createPaymentDraft(), enabled: true, alipayAppId: '1234' }
  expect(paymentErrors(draft, {}, {}).alipaySellerId).toBe('invalidAlipayId')
  expect(
    paymentErrors({ ...draft, simulation: true }, {}, {}).alipaySellerId
  ).toBeUndefined()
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
