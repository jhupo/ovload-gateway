import { useRef, type ChangeEvent } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Camera, Loader2, ShieldCheck, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { ApiError } from '@/api/errors'
import {
  ALLOWED_AVATAR_MIME_TYPES,
  MAX_AVATAR_UPLOAD_BYTES,
  deleteProfileAvatar,
  uploadProfileAvatar,
  type ProfileAvatarMetadata,
} from '@/api/profile-avatar'
import { formatBalanceUsd } from '@/lib/usd'
import { useWallet } from '@/hooks/use-wallet'
import { useWorkspaceProfile } from '@/hooks/use-workspace-profile'
import { Button } from '@/components/ui/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { ProfileAvatar } from '@/components/profile-avatar'

export function ProfileSummary() {
  const { t, i18n } = useTranslation()
  const queryClient = useQueryClient()
  const fileInputRef = useRef<HTMLInputElement | null>(null)
  const { profile, avatarMeta, avatarQueryKey, audience, isAvatarLoading } =
    useWorkspaceProfile()
  const wallet = useWallet()
  const unknown = t('featureAvailability.unknown')

  const handleAvatarError = (err: unknown) => {
    if (err instanceof ApiError && err.status === 409) {
      void queryClient.invalidateQueries({ queryKey: avatarQueryKey })
    }
    toast.error(
      err instanceof Error ? err.message : t('personalProfile.avatarError')
    )
  }

  const uploadMutation = useMutation({
    mutationFn: async (file: File) => {
      if (!audience || !avatarMeta) throw new Error(t('auth.error'))
      return uploadProfileAvatar(audience, file, avatarMeta.revision)
    },
    onSuccess: (updated: ProfileAvatarMetadata) => {
      queryClient.setQueryData(avatarQueryKey, updated)
      toast.success(t('personalProfile.avatarUpdated'))
    },
    onError: handleAvatarError,
  })

  const deleteMutation = useMutation({
    mutationFn: async () => {
      if (!audience || !avatarMeta) throw new Error(t('auth.error'))
      return deleteProfileAvatar(audience, avatarMeta.revision)
    },
    onSuccess: (updated: ProfileAvatarMetadata) => {
      queryClient.setQueryData(avatarQueryKey, updated)
      toast.success(t('personalProfile.avatarRemoved'))
    },
    onError: handleAvatarError,
  })

  const busy = uploadMutation.isPending || deleteMutation.isPending
  const avatarReady = Boolean(audience && avatarMeta && !isAvatarLoading)

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0]
    event.target.value = ''
    if (!file) return
    if (
      !ALLOWED_AVATAR_MIME_TYPES.includes(
        file.type as (typeof ALLOWED_AVATAR_MIME_TYPES)[number]
      )
    ) {
      toast.error(t('personalProfile.avatarFormatError'))
      return
    }
    if (file.size > MAX_AVATAR_UPLOAD_BYTES) {
      toast.error(t('personalProfile.avatarSizeError'))
      return
    }
    uploadMutation.mutate(file)
  }

  const stats = audience === 'management' ? [
    [t('workspaceUi.accountType'), t('workspaceUi.admin')],
    [t('personalProfile.registered'), profile.registeredAt ? new Date(profile.registeredAt).toLocaleDateString(i18n.language) : unknown],
  ] : [
    [
      t('personalProfile.balance'),
      formatBalanceUsd(wallet.data?.available_usd, i18n.language),
    ],
    [
      t('personalProfile.concurrency'),
      profile.concurrencyLimit == null
        ? unknown
        : String(profile.concurrencyLimit),
    ],
    [
      t('personalProfile.registered'),
      profile.registeredAt
        ? `${new Intl.DateTimeFormat(i18n.language, { timeZone: 'UTC', year: 'numeric', month: '2-digit', day: '2-digit' }).format(new Date(profile.registeredAt))} UTC`
        : unknown,
    ],
  ]
  return (
    <section
      aria-label={t('personalProfile.account')}
      data-testid='profile-summary'
      className='relative flex min-w-0 flex-col gap-5 overflow-hidden rounded-xl border bg-card p-5 shadow-xs @3xl/profile:col-span-1 @3xl/profile:row-span-2 @3xl/profile:self-start'
    >
      <div className='absolute inset-x-0 top-0 h-20 bg-gradient-to-br from-primary/15 via-muted to-muted/40' aria-hidden='true' />
      <div className='relative flex min-w-0 flex-col items-start gap-3 pt-5'>
        <input
          ref={fileInputRef}
          type='file'
          accept={ALLOWED_AVATAR_MIME_TYPES.join(',')}
          tabIndex={-1}
          aria-hidden='true'
          className='sr-only'
          onChange={handleFileChange}
        />
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type='button'
              disabled={!avatarReady || busy}
              aria-label={t('personalProfile.chooseAvatar')}
              onClick={() => fileInputRef.current?.click()}
              className='group relative size-20 ring-4 ring-card shrink-0 cursor-pointer rounded-full outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:cursor-not-allowed disabled:opacity-60'
            >
              <ProfileAvatar
                username={profile.username}
                avatar={profile.avatar}
                className='size-20 text-xl'
              />
              <span
                aria-hidden='true'
                className='absolute inset-0 flex items-center justify-center rounded-full bg-black/45 text-white opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100'
              >
                {busy ? (
                  <Loader2 className='size-4 animate-spin' />
                ) : (
                  <Camera className='size-4' />
                )}
              </span>
            </button>
          </TooltipTrigger>
          <TooltipContent>{t('personalProfile.chooseAvatar')}</TooltipContent>
        </Tooltip>
        <div className='min-w-0 space-y-1'>
          <h2 className='text-base font-semibold break-all'>
            {profile.username}
          </h2>
          {profile.email && <p className='text-sm break-all text-muted-foreground'>{profile.email}</p>}
          <div className='inline-flex items-center gap-1.5 rounded-md bg-muted px-2 py-1 text-xs font-medium'>
            <ShieldCheck className='size-3.5' />{t(audience === 'management' ? 'workspaceUi.admin' : 'workspaceUi.customer')}
          </div>
          {avatarMeta?.has_avatar && (
            <Button
              type='button'
              variant='ghost'
              size='sm'
              disabled={busy}
              onClick={() => deleteMutation.mutate()}
              className='h-6 px-1.5 text-xs text-muted-foreground hover:text-destructive'
            >
              <Trash2 className='me-1 size-3' />
              {t('personalProfile.removeAvatar')}
            </Button>
          )}
        </div>
      </div>
      <dl className='grid min-w-0 divide-y border-t'>
        {stats.map(([label, value]) => (
          <div
            key={label}
            className='flex min-w-0 items-center justify-between gap-3 py-3 last:pb-0'
          >
            <dt className='shrink-0 text-xs text-muted-foreground'>{label}</dt>
            <dd className='min-w-0 text-end text-sm font-semibold break-all tabular-nums'>
              {value}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  )
}
