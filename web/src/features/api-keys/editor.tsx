import { useState, type ComponentProps } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useBlocker } from '@tanstack/react-router'
import { isFuture } from 'date-fns'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { commercePageKey, exportCommercePages } from '@/api/commerce'
import type { ModelKey, ModelKeyGroup, ModelKeyInput } from '@/api/model-keys'
import { hasIdentitySession, useIdentitySession } from '@/stores/identity-session'
import { useRecordFormat } from '@/hooks/use-record-format'
import { DateTimePicker } from '@/components/date-time-picker'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { FieldLayout } from '@/components/field-layout'
import { QueryState } from '@/components/query-state'

export function KeyEditor({
  record,
  groups,
  pending,
  saveDisabled,
  onSave,
  onClose,
  onCloseAutoFocus,
}: {
  record?: ModelKey
  groups: ModelKeyGroup[]
  pending: boolean
  saveDisabled: boolean
  onSave: (input: ModelKeyInput, group: string) => void
  onClose: () => void
  onCloseAutoFocus?: ComponentProps<typeof DialogContent>['onCloseAutoFocus']
}) {
  const { t } = useTranslation()
  const tr = (key: string) => t(`liveKeys.${key}`)
  const { date } = useRecordFormat()
  const sessionId = useIdentitySession((state) => state.session?.id)
  const [initial] = useState(() => ({
    name: record?.name ?? '',
    group: record?.group_id ?? groups[0]?.id ?? '',
    concurrency: String(record?.limits.max_concurrency ?? 4),
    rpm: String(record?.limits.requests_per_minute ?? 60),
    billing: record?.billing_source ?? 'wallet',
    subscription: record?.subscription_id ?? '',
    expires: record?.expires_at?.slice(0, 16) ?? '',
  }))
  const [draft, setDraft] = useState(initial)
  const subscriptions = useQuery({
    queryKey: [...commercePageKey('customer', sessionId, 'records'), 'active-key-options'],
    queryFn: ({ signal }) => exportCommercePages(
      { audience: 'customer', sessionId, scope: 'records', params: new URLSearchParams({ status: 'active' }) },
      (page) => page.records,
      signal
    ),
    enabled: !!sessionId && draft.billing === 'subscription',
  })
  const activeSubscriptions = subscriptions.data ?? []
  const boundSubscription = record?.subscription_id
  const [invalid, setInvalid] = useState<Exclude<keyof typeof draft, 'billing'> | null>(null)
  const [discard, setDiscard] = useState(false)
  const dirty = JSON.stringify(initial) !== JSON.stringify(draft)
  const blocker = useBlocker({
    shouldBlockFn: () => dirty && hasIdentitySession(),
    enableBeforeUnload: dirty,
    withResolver: true,
  })
  const close = () => {
    if (pending) return
    if (dirty) setDiscard(true)
    else onClose()
  }
  const change = <Field extends keyof typeof draft,>(field: Field, value: (typeof draft)[Field]) => {
    setDraft((previous) => ({ ...previous, [field]: value }))
    if (invalid === field || (field === 'billing' && invalid === 'subscription')) setInvalid(null)
  }
  function submit() {
    if (draft.billing === 'unconfirmed') return
    const expiresChanged = draft.expires !== initial.expires
    const expiry = expiresChanged
      ? draft.expires && `${draft.expires}:00Z`
      : record?.expires_at
    const expiresAt = expiry ? Date.parse(expiry) : null
    const issue =
      !draft.name.trim() ||
      new TextEncoder().encode(draft.name.trim()).length > 128 ||
      /\p{Cc}/u.test(draft.name)
        ? 'name'
        : !record && !groups.some((group) => group.id === draft.group)
          ? 'group'
          : !/^\d{1,5}$/.test(draft.concurrency) ||
              Number(draft.concurrency) < 1 ||
              Number(draft.concurrency) > 10000
            ? 'concurrency'
            : !/^\d{1,7}$/.test(draft.rpm) ||
                Number(draft.rpm) < 1 ||
                Number(draft.rpm) > 1000000
              ? 'rpm'
              : expiresAt !== null &&
                  !isFuture(expiresAt)
                ? 'expires'
                : draft.billing === 'subscription' &&
                    !activeSubscriptions.some((subscription) =>
                      subscription.id === draft.subscription && Date.parse(subscription.end) > Date.now()
                    )
                  ? 'subscription'
                  : null
    setInvalid(issue)
    if (issue) {
      toast.error(validationMessage(issue), { id: 'api-key-validation' })
      document.getElementById(`live-key-${issue}`)?.focus()
      return
    }
    onSave(
      {
        name: draft.name.trim(),
        billing_source: draft.billing,
        subscription_id: draft.billing === 'subscription' ? draft.subscription : null,
        limits: {
          max_concurrency: Number(draft.concurrency),
          requests_per_minute: Number(draft.rpm),
        },
        expires_at: !expiresChanged
          ? record?.expires_at ?? null
          : expiresAt !== null ? new Date(expiresAt).toISOString() : null,
      },
      draft.group
    )
  }
  function validationMessage(field: Exclude<keyof typeof draft, 'billing'>): string {
    switch (field) {
      case 'name':
        return t('liveKeys.validationName')
      case 'group':
        return t('liveKeys.validationGroup')
      case 'concurrency':
        return t('liveKeys.validationConcurrency')
      case 'rpm':
        return t('liveKeys.validationRpm')
      case 'expires':
        return t('liveKeys.validationExpires')
      case 'subscription':
        return t('liveKeys.validationSubscription')
    }
  }
  function fieldProps(field: keyof typeof draft) {
    const id = `live-key-${field}`
    return {
      id,
      'aria-invalid': invalid === field || undefined,
      'aria-describedby': invalid === field ? `${id}-error` : undefined,
    }
  }
  const errorFor = (field: Exclude<keyof typeof draft, 'billing'>) =>
    invalid === field ? validationMessage(field) : null
  return (
    <>
      <Dialog open onOpenChange={(open) => !open && close()}>
        <DialogContent
          className='grid-rows-[auto_minmax(0,1fr)_auto] overflow-hidden max-sm:p-4'
          onCloseAutoFocus={onCloseAutoFocus}
          onInteractOutside={(event) => {
            if (dirty || pending) event.preventDefault()
          }}
          onEscapeKeyDown={(event) => {
            if (pending) event.preventDefault()
          }}
        >
          <DialogHeader>
            <DialogTitle>{tr(record ? 'edit' : 'create')}</DialogTitle>
            <DialogDescription className='sr-only'>
              {tr('title')}
            </DialogDescription>
          </DialogHeader>
          <form
            id='live-key-editor'
            className='-mx-1 grid min-h-0 gap-4 overflow-y-auto overscroll-contain px-1 py-1'
            noValidate
            onSubmit={(event) => {
              event.preventDefault()
              if (!pending && !saveDisabled) submit()
            }}
          >
            <FieldLayout id='live-key-name' label={tr('name')} error={errorFor('name')}>
              <Input
                {...fieldProps('name')}
                value={draft.name}
                required
                onChange={(event) => change('name', event.target.value)}
              />
            </FieldLayout>
            <FieldLayout id='live-key-group' label={tr('group')} error={errorFor('group')}>
              {record ? (
                <Input
                  id='live-key-group'
                  value={groups.find((group) => group.id === record.group_id)?.name ?? record.group_id}
                  readOnly
                />
              ) : (
                <Select
                  value={draft.group}
                  onValueChange={(value) => change('group', value)}
                >
                  <SelectTrigger {...fieldProps('group')} className='w-full'>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {groups.map((group) => (
                      <SelectItem key={group.id} value={group.id}>
                        {group.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              )}
            </FieldLayout>
            <FieldLayout id='live-key-billing' label={tr('billing')}>
              <Select
                value={draft.billing === 'unconfirmed' ? '' : draft.billing}
                onValueChange={(value) => change('billing', value === 'subscription' ? 'subscription' : 'wallet')}
              >
                <SelectTrigger id='live-key-billing' className='w-full'>
                  <SelectValue placeholder={tr('unconfirmed')} />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value='wallet'>{tr('wallet')}</SelectItem>
                  <SelectItem value='subscription'>{tr('subscription')}</SelectItem>
                </SelectContent>
              </Select>
            </FieldLayout>
            {draft.billing === 'subscription' && (
              <FieldLayout
                id='live-key-subscription'
                label={tr('selectSubscription')}
                error={errorFor('subscription')}
              >
                <Select value={draft.subscription} onValueChange={(value) => change('subscription', value)}>
                  <SelectTrigger {...fieldProps('subscription')} className='w-full min-w-0'>
                    <SelectValue placeholder={subscriptions.isPending ? t('common.loading') : tr('selectSubscription')} />
                  </SelectTrigger>
                  <SelectContent>
                    {boundSubscription && !activeSubscriptions.some((subscription) => subscription.id === boundSubscription) && (
                      <SelectItem value={boundSubscription} disabled>
                        {record?.subscription_name || boundSubscription}
                        {subscriptions.isSuccess && ' · ' + tr('inactiveSubscription')}
                      </SelectItem>
                    )}
                    {activeSubscriptions.map((subscription) => (
                      <SelectItem key={subscription.id} value={subscription.id}>
                        {subscription.plan.name} · #{subscription.displayId} · {date(subscription.end)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                {subscriptions.isError && (
                  <QueryState error={subscriptions.error} retry={subscriptions.refetch} busy={subscriptions.isFetching} />
                )}
              </FieldLayout>
            )}
            <div className='grid gap-4 min-[380px]:grid-cols-2'>
              {(['concurrency', 'rpm'] as const).map((field) => (
                <FieldLayout key={field} id={`live-key-${field}`} label={tr(field)} error={errorFor(field)}>
                  <Input
                    {...fieldProps(field)}
                    type='number'
                    min='1'
                    max={field === 'rpm' ? 1000000 : 10000}
                    step='1'
                    value={draft[field]}
                    onChange={(event) => change(field, event.target.value)}
                  />
                </FieldLayout>
              ))}
            </div>
            <FieldLayout id='live-key-expires' label={tr('expires')} error={errorFor('expires')}>
              <DateTimePicker
                {...fieldProps('expires')}
                label={tr('expires')}
                value={draft.expires}
                onChange={(value) => change('expires', value)}
              />
            </FieldLayout>
          </form>
          <DialogFooter>
            <Button variant='outline' disabled={pending} onClick={close}>
              {tr('cancel')}
            </Button>
            <Button form='live-key-editor' type='submit' disabled={pending || saveDisabled || draft.billing === 'unconfirmed'}>
              {tr(record ? 'save' : 'create')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <ConfirmDialog
        open={discard || blocker.status === 'blocked'}
        onOpenChange={(open) => {
          if (!open) {
            setDiscard(false)
            blocker.reset?.()
          }
        }}
        title={tr('discard')}
        desc={<span className='sr-only'>{tr('discard')}</span>}
        confirmText={t('common.discard')}
        destructive
        handleConfirm={() => {
          if (blocker.status === 'blocked') blocker.proceed()
          else onClose()
        }}
      />
    </>
  )
}
