import { useId } from 'react'
import { Copy, Handshake } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { useEngagement, type ReferralState } from '@/hooks/use-engagement'
import { useWorkspaceVisibility } from '@/hooks/use-workspace-settings'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'

function InvitationField({
  label,
  copyLabel,
  value,
}: {
  label: string
  copyLabel: string
  value: string
}) {
  const id = useId()
  const { t } = useTranslation()
  return (
    <div className='min-w-0 space-y-2'>
      <Label htmlFor={id}>{label}</Label>
      <div className='flex gap-2'>
        <Input
          id={id}
          readOnly
          value={value}
          placeholder={t('featureAvailability.unknown')}
          className='min-w-0 font-mono text-xs'
        />
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type='button'
              variant='outline'
              size='icon'
              className='size-9 shrink-0'
              aria-label={copyLabel}
              disabled={!value}
              onClick={() => {
                void navigator.clipboard
                  .writeText(value)
                  .then(() => toast.success(copyLabel))
                  .catch(() => toast.error(t('auth.error')))
              }}
            >
              <Copy className='size-4' />
            </Button>
          </TooltipTrigger>
          <TooltipContent>{copyLabel}</TooltipContent>
        </Tooltip>
      </div>
    </div>
  )
}

export function ProfileInvitation() {
  const { t } = useTranslation()
  const visibility = useWorkspaceVisibility()
  const enabled = visibility.data?.referral === true
  const state = useEngagement<ReferralState>('referrals', enabled)
  if (!enabled) return null
  const tr = (key: string) => t(`personalReferrals.${key}`)
  const code = state.data?.summary.code ?? ''
  const link = code
    ? `${window.location.origin}/sign-up?ref=${encodeURIComponent(code)}`
    : ''
  return (
    <Card className='gap-4 py-5 shadow-none'>
      <CardHeader className='px-5'>
        <CardTitle className='flex items-center gap-2 text-base font-semibold'>
          <Handshake className='size-4 text-muted-foreground' aria-hidden='true' />
          <span>{t('sidebar.referrals')}</span>
        </CardTitle>
      </CardHeader>
      <CardContent className='px-5'>
        <div
          className='grid min-w-0 gap-4 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)]'
          aria-label={tr('invitation')}
        >
          <InvitationField
            label={tr('code')}
            copyLabel={tr('copyCode')}
            value={code}
          />
          <InvitationField
            label={tr('link')}
            copyLabel={tr('copyLink')}
            value={link}
          />
        </div>
      </CardContent>
    </Card>
  )
}
