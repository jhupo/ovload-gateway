export type LotteryRound = {
  status?: 'drawn' | 'cancelled'
  id: number
  participants: number
  winners: number
  rewardCents: number
  drawnAt: string
}
