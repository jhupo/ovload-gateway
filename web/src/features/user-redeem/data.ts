export type PersonalRedemption = {
  id: string
  maskedCode: string
  type: 'balance' | 'plan'
  creditCents: number | null
  plan: string | null
  redeemedAt: string
}
