import { useState } from 'react'
import { Check, Copy, KeyRound, Layers, ShieldAlert, Terminal } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { Header } from '@/components/layout/header'
import { Main } from '@/components/layout/main'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { CustomerCatalog } from './customer-catalog'

type ProtocolExample = {
  id: string
  labelKey: string
  endpoint: string
  authHeader: string
  code: (baseUrl: string) => string
}

const PROTOCOL_EXAMPLES: ProtocolExample[] = [
  {
    id: 'openai-responses',
    labelKey: 'helpCenter.protocols.openaiResponses',
    endpoint: 'POST /v1/responses',
    authHeader: 'Authorization: Bearer <API_KEY>',
    code: (baseUrl) =>
      `curl -X POST "${baseUrl}/v1/responses" \\
  -H "Authorization: Bearer $OVLOAD_API_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{
    "model": "gpt-5.4",
    "input": "Explain HTTP/2 multiplexing in one sentence."
  }'`,
  },
  {
    id: 'openai-chat',
    labelKey: 'helpCenter.protocols.openaiChat',
    endpoint: 'POST /v1/chat/completions',
    authHeader: 'Authorization: Bearer <API_KEY>',
    code: (baseUrl) =>
      `curl -X POST "${baseUrl}/v1/chat/completions" \\
  -H "Authorization: Bearer $OVLOAD_API_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{
    "model": "gpt-5.4",
    "messages": [
      { "role": "user", "content": "Hello from Ovload Gateway!" }
    ]
  }'`,
  },
  {
    id: 'anthropic-messages',
    labelKey: 'helpCenter.protocols.claudeMessages',
    endpoint: 'POST /v1/messages',
    authHeader: 'x-api-key: <API_KEY>',
    code: (baseUrl) =>
      `curl -X POST "${baseUrl}/v1/messages" \\
  -H "x-api-key: $OVLOAD_API_KEY" \\
  -H "anthropic-version: 2023-06-01" \\
  -H "Content-Type: application/json" \\
  -d '{
    "model": "claude-sonnet-4-6",
    "max_tokens": 1024,
    "messages": [
      { "role": "user", "content": "Summarize REST vs gRPC." }
    ]
  }'`,
  },
  {
    id: 'gemini-native',
    labelKey: 'helpCenter.protocols.geminiNative',
    endpoint: 'POST /v1beta/models/{model}:generateContent',
    authHeader: 'x-goog-api-key: <API_KEY>',
    code: (baseUrl) =>
      `curl -X POST "${baseUrl}/v1beta/models/gemini-2.5-pro:generateContent" \\
  -H "x-goog-api-key: $OVLOAD_API_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{
    "contents": [
      { "role": "user", "parts": [{ "text": "Hello Gemini!" }] }
    ]
  }'`,
  },
]

const STATUS_GUIDES = [
  { code: '401', key: 'unauthorized' },
  { code: '402', key: 'paymentRequired' },
  { code: '429', key: 'rateLimited' },
  { code: '502 / 503', key: 'upstreamUnavailable' },
] as const

export function HelpCenter({ customer = false }: { customer?: boolean } = {}) {
  const { t } = useTranslation()
  const { data: site } = useSiteIdentity()
  const [copiedId, setCopiedId] = useState<string | null>(null)

  const baseUrl =
    site?.endpoint?.trim().replace(/\/+$/, '') ||
    (typeof window !== 'undefined'
      ? window.location.origin
      : 'https://gateway.example.com')

  const handleCopy = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text)
      setCopiedId(id)
      toast.success(t('helpCenter.copied'))
      window.setTimeout(() => {
        setCopiedId((current) => (current === id ? null : current))
      }, 1500)
    } catch {
      toast.error(t('helpCenter.copyFailed'))
    }
  }

  return (
    <>
      {!customer && <Header />}

      <Main className='flex min-w-0 flex-1 flex-col gap-6 [&_[data-slot=card]]:min-w-0'>
        <div className='space-y-1'>
          <h1 className='text-2xl font-bold tracking-tight'>
            {t('helpCenter.title')}
          </h1>
          <p className='text-sm text-muted-foreground'>
            {t('helpCenter.subtitle', {
              brand: site?.name || 'Ovload Gateway',
            })}
          </p>
        </div>

        {customer && <CustomerCatalog />}
        <div className='grid min-w-0 grid-cols-[minmax(0,1fr)] gap-4 md:grid-cols-2'>
          <Card>
            <CardHeader className='pb-3'>
              <div className='flex items-center gap-2'>
                <Layers className='size-4 text-muted-foreground' />
                <CardTitle className='text-base'>
                  {t('helpCenter.baseUrlTitle')}
                </CardTitle>
              </div>
              <CardDescription>
                {t('helpCenter.baseUrlDescription')}
              </CardDescription>
            </CardHeader>
            <CardContent className='flex items-center justify-between gap-3'>
              <code className='min-w-0 flex-1 truncate rounded-md bg-muted px-3 py-2 font-mono text-xs sm:text-sm'>
                {baseUrl}
              </code>
              <Button
                type='button'
                variant='outline'
                size='sm'
                onClick={() => handleCopy('base-url', baseUrl)}
              >
                {copiedId === 'base-url' ? (
                  <Check className='me-1.5 size-3.5' />
                ) : (
                  <Copy className='me-1.5 size-3.5' />
                )}
                {t('helpCenter.copy')}
              </Button>
            </CardContent>
          </Card>

          <Card>
            <CardHeader className='pb-3'>
              <div className='flex items-center gap-2'>
                <KeyRound className='size-4 text-muted-foreground' />
                <CardTitle className='text-base'>
                  {t('helpCenter.authTitle')}
                </CardTitle>
              </div>
              <CardDescription>{t('helpCenter.authDescription')}</CardDescription>
            </CardHeader>
            <CardContent className='space-y-2 text-xs sm:text-sm'>
              <div className='flex flex-wrap items-center justify-between gap-2 rounded-md border px-3 py-1.5'>
                <span className='text-muted-foreground'>OpenAI / xAI</span>
                <code className='font-mono text-xs'>Authorization: Bearer &lt;API_KEY&gt;</code>
              </div>
              <div className='flex flex-wrap items-center justify-between gap-2 rounded-md border px-3 py-1.5'>
                <span className='text-muted-foreground'>Anthropic Claude</span>
                <code className='font-mono text-xs'>x-api-key: &lt;API_KEY&gt;</code>
              </div>
              <div className='flex flex-wrap items-center justify-between gap-2 rounded-md border px-3 py-1.5'>
                <span className='text-muted-foreground'>Google Gemini</span>
                <code className='font-mono text-xs'>x-goog-api-key: &lt;API_KEY&gt;</code>
              </div>
            </CardContent>
          </Card>
        </div>

        <Card id='quick-start' className='scroll-mt-4'>
          <CardHeader>
            <div className='flex items-center gap-2'>
              <Terminal className='size-4 text-muted-foreground' />
              <CardTitle className='text-base'>
                {t('helpCenter.quickStartTitle')}
              </CardTitle>
            </div>
            <CardDescription>
              {t('helpCenter.quickStartDescription')}
            </CardDescription>
          </CardHeader>
          <CardContent>
            <Tabs defaultValue={PROTOCOL_EXAMPLES[0].id} className='min-w-0 space-y-4'>
              <TabsList className='grid w-full grid-cols-2 gap-1 sm:w-fit sm:grid-cols-4'>
                {PROTOCOL_EXAMPLES.map((item) => (
                  <TabsTrigger key={item.id} value={item.id} className='min-h-11 text-center wrap-anywhere whitespace-normal sm:min-h-8'>
                    {t(item.labelKey)}
                  </TabsTrigger>
                ))}
              </TabsList>
              {PROTOCOL_EXAMPLES.map((item) => {
                const snippet = item.code(baseUrl)
                return (
                  <TabsContent key={item.id} value={item.id} className='min-w-0 space-y-3'>
                    <div className='flex min-w-0 flex-wrap items-center justify-between gap-2'>
                      <div className='flex min-w-0 flex-wrap items-center gap-2'>
                        <Badge variant='secondary' className='h-auto max-w-full font-mono text-xs wrap-anywhere whitespace-normal'>
                          {item.endpoint}
                        </Badge>
                        <span className='min-w-0 text-xs wrap-anywhere text-muted-foreground'>
                          {item.authHeader}
                        </span>
                      </div>
                      <Button
                        type='button'
                        variant='outline'
                        size='sm'
                        onClick={() => handleCopy(item.id, snippet)}
                      >
                        {copiedId === item.id ? (
                          <Check className='me-1.5 size-3.5' />
                        ) : (
                          <Copy className='me-1.5 size-3.5' />
                        )}
                        {t('helpCenter.copy')}
                      </Button>
                    </div>
                    <pre tabIndex={0} aria-label={t(item.labelKey)} className='max-w-full overflow-x-auto rounded-lg border bg-muted/50 p-4 font-mono text-xs leading-relaxed focus-visible:outline-2 focus-visible:outline-ring'>
                      <code>{snippet}</code>
                    </pre>
                  </TabsContent>
                )
              })}
            </Tabs>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <div className='flex items-center gap-2'>
              <ShieldAlert className='size-4 text-muted-foreground' />
              <CardTitle className='text-base'>
                {t('helpCenter.troubleshootingTitle')}
              </CardTitle>
            </div>
            <CardDescription>
              {t('helpCenter.troubleshootingDescription')}
            </CardDescription>
          </CardHeader>
          <CardContent className='grid gap-3 sm:grid-cols-2'>
            {STATUS_GUIDES.map((item) => (
              <div
                key={item.code}
                className='space-y-1.5 rounded-lg border p-3.5'
              >
                <div className='flex items-center gap-2'>
                  <Badge variant='outline' className='font-mono text-xs'>
                    HTTP {item.code}
                  </Badge>
                  <span className='text-sm font-medium'>
                    {t(`helpCenter.errors.${item.key}.title`)}
                  </span>
                </div>
                <p className='text-xs leading-relaxed text-muted-foreground'>
                  {t(`helpCenter.errors.${item.key}.description`)}
                </p>
              </div>
            ))}
          </CardContent>
        </Card>
      </Main>
    </>
  )
}
