import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Wallet } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { payments } from '@/api/payments'
import { useIdentitySession } from '@/stores/identity-session'
import { formatBalanceUsd } from '@/lib/usd'
import { useWallet } from '@/hooks/use-wallet'
import { Badge } from '@/components/ui/badge'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { QueryState } from '@/components/query-state'
import { BalanceForm } from './balance-form'
import { BillingLayout } from './layout'
import { PaymentOrder } from './payment-order'
import { PlanList } from './plan-list'
import { usePaymentOrder } from './use-payment-order'

export function UserRecharge() {
  const owner = useIdentitySession((state) => state.session?.id)
  return owner ? <UserRechargeContent key={owner} owner={owner} /> : null
}

function UserRechargeContent({ owner }: { owner: string }) {
  const { t, i18n } = useTranslation()
  const checkout = usePaymentOrder()
  const [view, setView] = useState(() =>
    checkout.intent && 'planId' in checkout.intent ? 'plans' : 'balance'
  )
  const config = useQuery({
    queryKey: ['payment-config', owner],
    queryFn: ({ signal }) => payments.config(signal),
    refetchInterval: 30_000,
    retry: false,
  })
  const settings = config.data
  const balance = settings?.enabled && settings.methods.length > 0
  const plans = settings?.subscriptionEnabled && settings.methods.length > 0
  const active = balance && plans ? view : plans ? 'plans' : 'balance'
  const wallet = useWallet(!!balance && active === 'balance')
  return (
    <BillingLayout onPay={checkout.resume}>
      <PaymentOrder checkout={checkout} />
      {(config.isPending || config.isError) && (
        <QueryState
          error={config.error}
          retry={config.refetch}
          busy={config.isFetching}
        />
      )}
      {config.isSuccess && !balance && !plans && (
        <p
          role='status'
          className='py-12 text-center text-sm text-muted-foreground'
        >
          {t('userRecharge.closed')}
        </p>
      )}
      {settings && !config.isError && (balance || plans) && (
        <Tabs
          value={active}
          onValueChange={setView}
          className='@container/recharge min-w-0 gap-4 sm:gap-5'
        >
          <div className='flex flex-wrap items-center justify-between gap-3'>
            <TabsList
              aria-label={t('userRecharge.views')}
              className='w-full sm:w-fit'
            >
              {balance && (
                <TabsTrigger
                  className='min-h-10 whitespace-normal sm:min-h-8 sm:flex-none sm:px-4 sm:whitespace-nowrap'
                  value='balance'
                >
                  {t('userRecharge.balanceRecharge')}
                </TabsTrigger>
              )}
              {plans && (
                <TabsTrigger
                  className='min-h-10 whitespace-normal sm:min-h-8 sm:flex-none sm:px-4 sm:whitespace-nowrap'
                  value='plans'
                >
                  {t('userRecharge.plans')}
                </TabsTrigger>
              )}
            </TabsList>
            {settings.simulation && (
              <Badge variant='secondary'>{t('userRecharge.simulation')}</Badge>
            )}
            {active === 'balance' && (
              <div className='flex w-full items-center gap-2 text-sm text-muted-foreground sm:w-auto'>
                <Wallet className='size-4' />
                {t('userRecharge.balance')}
                <strong
                  data-testid='recharge-balance'
                  className='ms-auto text-lg font-semibold text-foreground tabular-nums'
                >
                  {formatBalanceUsd(wallet.data?.available_usd, i18n.language)}
                </strong>
              </div>
            )}
          </div>
          {balance && (
            <TabsContent value='balance' className='m-0 space-y-4'>
              {wallet.isError && (
                <QueryState
                  error={wallet.error}
                  retry={wallet.refetch}
                  busy={wallet.isFetching}
                />
              )}
              <BalanceForm config={settings} checkout={checkout} />
            </TabsContent>
          )}
          {plans && (
            <TabsContent value='plans' className='m-0'>
              <PlanList methods={settings.methods} simulation={settings.simulation} checkout={checkout} />
            </TabsContent>
          )}
        </Tabs>
      )}
    </BillingLayout>
  )
}
