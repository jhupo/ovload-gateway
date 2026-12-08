import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { platformIds, type AccountPlatform } from '@/lib/upstream-platforms'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import { fetchEffectiveProfile } from './profile-api'

const clients = {
  openai: { provider: 'OpenAI', cli: 'Codex CLI' },
  claude: { provider: 'Claude', cli: 'Claude Code' },
  gemini: { provider: 'Gemini', cli: 'Antigravity CLI' },
  xai: { provider: 'xAI', cli: 'Grok CLI' },
} satisfies Record<AccountPlatform, { provider: string; cli: string }>

function RequestHeaders({
  title,
  headers,
}: {
  title: string
  headers?: Record<string, string>
}) {
  if (!headers || !Object.keys(headers).length) return null

  return (
    <div className='space-y-2'>
      <h4 className='text-sm font-medium'>{title}</h4>
      <dl className='space-y-2 rounded-md border bg-muted/40 p-3 font-mono text-xs'>
        {Object.entries(headers).map(([name, value]) => (
          <div key={name} className='min-w-0 space-y-0.5'>
            <dt className='break-all text-muted-foreground'>{name}</dt>
            <dd className='break-all'>{value}</dd>
          </div>
        ))}
      </dl>
    </div>
  )
}

function RequestProfileCard({ provider }: { provider: AccountPlatform }) {
  const { t } = useTranslation('gatewayProfiles')
  const client = clients[provider]
  const { data, isPending, isError, refetch } = useQuery({
    queryKey: ['gateway-settings', 'effective-client-profile', provider],
    queryFn: ({ signal }) => fetchEffectiveProfile(provider, signal),
    refetchInterval: 60_000,
  })

  return (
    <Card className='min-w-0 gap-4'>
      <CardHeader>
        <CardTitle>
          <h3>{client.provider}</h3>
        </CardTitle>
        <CardDescription>{client.cli} · OAuth</CardDescription>
      </CardHeader>
      <CardContent className='space-y-4'>
        {isPending && (
          <div className='space-y-3' role='status' aria-label={t('loading')}>
            <Skeleton className='h-5 w-32' />
            <Skeleton className='h-16 w-full' />
          </div>
        )}
        {isError && (
          <div className='flex flex-wrap items-center justify-between gap-2'>
            <p role='status' className='text-sm text-destructive'>
              {t('loadFailed')}
            </p>
            <Button
              type='button'
              variant='outline'
              size='sm'
              onClick={() => void refetch()}
            >
              {t('retry')}
            </Button>
          </div>
        )}
        {data && (
          <>
            <dl className='grid grid-cols-1 gap-3 text-sm sm:grid-cols-2'>
              <div className='min-w-0'>
                <dt className='text-muted-foreground'>{t('clientIdentifier')}</dt>
                <dd className='break-all font-mono'>{data.clientIdentifier ?? '?'}</dd>
              </div>
              <div>
                <dt className='text-muted-foreground'>{t('activeVersion')}</dt>
                <dd className='font-mono'>{data.version ?? '?'}</dd>
              </div>
              <div>
                <dt className='text-muted-foreground'>{t('latestVersion')}</dt>
                <dd className={data.latestVersion ? 'font-mono' : undefined}>
                  {data.latestVersion ?? t('unverified')}
                </dd>
              </div>
              {data.checkedAtDisplay && (
                <div>
                  <dt className='text-muted-foreground'>{t('checkedAt')}</dt>
                  <dd className='tabular-nums'>{data.checkedAtDisplay}</dd>
                </div>
              )}
              <div className='min-w-0 space-y-1 sm:col-span-2'>
                <dt className='text-muted-foreground'>User-Agent</dt>
                <dd className='rounded-md border bg-muted/40 p-3 font-mono text-xs break-all'>
                  {data.userAgent}
                </dd>
              </div>
            </dl>
            {data.error && <p className='text-sm text-destructive'>{t('releaseCheckFailed')}</p>}
            <RequestHeaders title={t('headers')} headers={data.headers} />
            <RequestHeaders title={t('httpSse')} headers={data.httpSseHeaders} />
            <RequestHeaders title='WebSocket' headers={data.websocketHeaders} />
          </>
        )}
      </CardContent>
    </Card>
  )
}

export function RequestProfileSettings() {
  return (
    <div className='grid min-w-0 items-start gap-4 @2xl/gateway:grid-cols-2'>
      {platformIds.map((provider) => (
        <RequestProfileCard key={provider} provider={provider} />
      ))}
    </div>
  )
}
