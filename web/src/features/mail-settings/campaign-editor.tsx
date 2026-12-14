import { RequestErrorToast } from '@/components/request-error-toast'
import { useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Send, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { integrations } from '@/api/integrations'
import { useClockValue } from '@/hooks/use-clock'
import { useSiteIdentity } from '@/hooks/use-site-identity'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { RadioGroup, RadioGroupItem } from '@/components/ui/radio-group'
import { Tabs, TabsList, TabsContent, TabsTrigger } from '@/components/ui/tabs'
import { Skeleton } from '@/components/ui/skeleton'
import { Textarea } from '@/components/ui/textarea'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { DateTimePicker } from '@/components/date-time-picker'
import { useAnnouncementGroups } from '@/features/announcements/use-groups'
import {
  mailRequest,
  useMailQuery,
  useRecipientCount,
  type MailDraft,
  type Recipient,
  type Audience,
} from './campaign-api'
import { replaceVariables } from './templates'

function AudiencePicker({
  value,
  onChange,
  users,
}: {
  value: Audience
  onChange: (next: Audience) => void
  users: Recipient[]
}) {
  const { t } = useTranslation()
  const [search, setSearch] = useState('')
  const [known, setKnown] = useState(
    () => new Map(users.map((user) => [user.id, user.email]))
  )
  const groups = useAnnouncementGroups(value.kind === 'groups')
  const matches = useMailQuery<Recipient[]>(
    { action: 'search', query: search },
    value.kind === 'users'
  )
  const source = value.kind === 'groups' ? groups : matches
  const options =
    value.kind === 'groups'
      ? (groups.data ?? [])
          .filter(
            (g) =>
              g.enabled && g.name.toLowerCase().includes(search.toLowerCase())
          )
          .map((g) => ({ id: g.id, label: g.name }))
      : (matches.data ?? []).map((u) => ({
          id: u.id,
          label: `${u.name} · ${u.email}`,
        }))
  function toggle(id: string, label: string, checked: boolean) {
    if (value.kind === 'all') return
    if (checked) setKnown((old) => new Map(old).set(id, label))
    onChange({
      kind: value.kind,
      ids: checked
        ? [...value.ids, id]
        : value.ids.filter((item) => item !== id),
    })
  }
  return (
    <div className='min-w-0 space-y-3'>
      <RadioGroup
        aria-label={t('campaign.scope')}
        className='flex flex-wrap gap-x-5 gap-y-2'
        value={value.kind}
        onValueChange={(kind) => {
          setSearch('')
          onChange(
            kind === 'all'
              ? { kind }
              : { kind: kind === 'groups' ? 'groups' : 'users', ids: [] }
          )
        }}
      >
        {['users', 'groups', 'all'].map((kind) => (
          <Label key={kind} className='gap-2 py-1'>
            <RadioGroupItem value={kind} />
            {t(`campaign.${kind}`)}
          </Label>
        ))}
      </RadioGroup>
      {value.kind !== 'all' && (
        <>
          {!!value.ids.length && (
            <div className='flex max-h-24 flex-wrap gap-1 overflow-y-auto'>
              {value.ids.map((id) => (
                <Button
                  key={id}
                  size='sm'
                  variant='secondary'
                  className='h-7 max-w-full gap-1 px-2 text-xs'
                  onClick={() => toggle(id, '', false)}
                >
                  <span className='truncate'>
                    {known.get(id) ??
                      options.find((o) => o.id === id)?.label ??
                      id}
                  </span>
                  <X />
                </Button>
              ))}
            </div>
          )}
          <Input
            maxLength={160}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            aria-label={t('campaign.search')}
            placeholder={t(
              value.kind === 'users'
                ? 'campaign.search'
                : 'announcements.searchGroups'
            )}
          />
          <div className='h-32 overflow-y-auto rounded-md border p-1 text-sm'>
            {options.map((o) => (
              <label
                key={o.id}
                className='flex min-h-10 cursor-pointer items-center gap-2 rounded px-2 hover:bg-muted'
              >
                <Checkbox
                  checked={value.ids.includes(o.id)}
                  onCheckedChange={(v) => toggle(o.id, o.label, v === true)}
                />
                <span className='truncate'>{o.label}</span>
              </label>
            ))}
            {source.isPending ? (
              <div role='status' aria-label={t('common.loading')} className='px-2'>
                {[0, 1, 2].map((row) => (
                  <div key={row} className='flex h-10 items-center gap-2'>
                    <Skeleton className='size-4' />
                    <Skeleton className='h-4 w-2/3 max-w-64' />
                  </div>
                ))}
              </div>
            ) : source.error ? (
              value.kind === 'users' && <RequestErrorToast message={matches.error?.message} retry={matches.refetch} busy={matches.isFetching} />
            ) : !options.length && (
              <p className='p-2 text-muted-foreground'>
                {t('common.no_data')}
              </p>
            )}
          </div>
        </>
      )}
    </div>
  )
}

export function CampaignEditor({
  initial,
  users = [],
  onClose,
  restoreFocus,
}: {
  initial?: MailDraft
  users?: Recipient[]
  onClose: () => void
  restoreFocus?: () => void
}) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const site = useSiteIdentity()
  const [id] = useState(() => crypto.randomUUID())
  const [subject, setSubject] = useState(initial?.subject ?? '')
  const [body, setBody] = useState(initial?.body ?? '')
  const [audience, setAudience] = useState<Audience>(
    initial?.audience ?? { kind: 'users', ids: users.map((u) => u.id) }
  )
  const [scheduled, setScheduled] = useState(false)
  const [time, setTime] = useState('')
  const [testEmail, setTestEmail] = useState('')
  const [busy, setBusy] = useState(false)
  const [confirm, setConfirm] = useState(false)
  const [discard, setDiscard] = useState(false)
  const field = useRef<HTMLTextAreaElement>(null)
  const count = useRecipientCount(audience)
  const total = count.data?.total ?? 0
  const oversized = new TextEncoder().encode(body).length > 100000
  const valid = !!subject.trim() && !!body.trim() && !oversized
  const invalidTime = useClockValue(
    (now) => scheduled && !(Date.parse(time) > now)
  )
  const ready =
    valid &&
    total > 0 &&
    count.data?.available === true &&
    !count.isFetching &&
    !count.error &&
    !invalidTime &&
    !busy
  const preview = (text: string) =>
    replaceVariables(text, false, {
      site_name: site.data?.name ?? window.location.hostname,
      site_url: window.location.origin,
      date: new Date().toISOString().slice(0, 10),
      recipient_name: 'Demo user',
      recipient_email: testEmail.trim() || 'demo@example.com',
    })
  function close() {
    if (busy) return
    if (subject !== (initial?.subject ?? '') || body !== (initial?.body ?? ''))
      setDiscard(true)
    else onClose()
  }
  function insert(key: string) {
    const input = field.current
    if (!input) return
    input.setRangeText(
      `{{${key}}}`,
      input.selectionStart,
      input.selectionEnd,
      'end'
    )
    setBody(input.value)
    input.focus()
  }
  async function send(test: boolean) {
    if (busy || (!test && !ready)) return
    setBusy(true)
    try {
      const content = { subject: subject.trim(), body }
      if (test) {
        await integrations.mailTest(testEmail.trim(), content)
        toast.success(t('integrationSettings.testSucceeded'))
      } else {
        await mailRequest({
          action: 'create',
          id,
          content,
          audience,
          expected: total,
          scheduled: scheduled ? new Date(time).toISOString() : null,
        })
        toast.success(t('campaign.queued'))
        void client.invalidateQueries({ queryKey: ['mail-campaigns'] })
        onClose()
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : t('auth.error'))
      if (!test) void count.refetch()
    } finally {
      setBusy(false)
      setConfirm(false)
    }
  }
  return (
    <>
      <Dialog
        open
        onOpenChange={(v) => {
          if (!v) close()
        }}
      >
        <DialogContent
          className='flex max-h-[95dvh] flex-col gap-0 overflow-hidden p-0 sm:max-w-2xl'
          onCloseAutoFocus={(e) => {
            if (restoreFocus) {
              e.preventDefault()
              restoreFocus()
            }
          }}
        >
          <DialogHeader className='border-b p-5 text-start'>
            <DialogTitle>{t('campaign.new')}</DialogTitle>
            <DialogDescription className='sr-only'>
              {t('campaign.scope')}
            </DialogDescription>
          </DialogHeader>
          <fieldset
            disabled={busy}
            className='min-h-0 min-w-0 space-y-4 overflow-y-auto overscroll-contain p-5'
          >
            <AudiencePicker
              value={audience}
              onChange={setAudience}
              users={users}
            />
            <div className='space-y-2'>
              <Label htmlFor='mail-subject'>{t('campaign.subject')}</Label>
              <Input
                id='mail-subject'
                maxLength={160}
                value={subject}
                onChange={(e) => setSubject(e.target.value)}
              />
            </div>
            <Tabs defaultValue='edit'>
              <TabsList>
                <TabsTrigger value='edit'>{t('campaign.body')}</TabsTrigger>
                <TabsTrigger value='preview'>
                  {t('announcements.previewTab')}
                </TabsTrigger>
              </TabsList>
              <TabsContent value='edit' className='space-y-2'>
                <Textarea
                  ref={field}
                  aria-label={t('campaign.body')}
                  className='min-h-36'
                  maxLength={100000}
                  aria-invalid={oversized}
                  value={body}
                  onChange={(e) => setBody(e.target.value)}
                />
                <div className='flex flex-wrap gap-1'>
                  {[
                    'recipient_name',
                    'recipient_email',
                    'site_name',
                    'site_url',
                    'date',
                  ].map((key) => (
                    <Button
                      key={key}
                      variant='outline'
                      size='sm'
                      className='h-7 px-2 text-xs'
                      onClick={() => insert(key)}
                    >
                      {t(`campaign.${key}`)}
                    </Button>
                  ))}
                </div>
              </TabsContent>
              <TabsContent
                value='preview'
                className='min-h-36 space-y-3 rounded-md border p-4 text-sm break-words'
              >
                <strong>{preview(subject)}</strong>
                <div className='whitespace-pre-wrap'>{preview(body)}</div>
              </TabsContent>
            </Tabs>
            {oversized && <RequestErrorToast message={t('campaign.tooLong')} />}
            {count.error ? (
              <RequestErrorToast message={count.error.message} retry={count.refetch} busy={count.isFetching} />
            ) : count.data?.available === false && (
              <RequestErrorToast message={t('campaign.unavailable')} />
            )}
            <div className='flex gap-2'>
              <Input
                type='email'
                aria-label={t('campaign.test')}
                placeholder={t('campaign.test')}
                value={testEmail}
                onChange={(e) => setTestEmail(e.target.value)}
              />
              <Button
                variant='outline'
                disabled={!valid || !/^\S+@\S+\.\S+$/.test(testEmail.trim())}
                onClick={() => void send(true)}
              >
                {t('mailSettings.sendTest')}
              </Button>
            </div>
            <Label className='flex items-center gap-2'>
              <Checkbox
                checked={scheduled}
                onCheckedChange={(v) => setScheduled(v === true)}
              />
              {t('campaign.schedule')}
            </Label>
            {scheduled && (
              <DateTimePicker
                id='mail-schedule'
                label={t('campaign.time')}
                value={time}
                onChange={setTime}
                aria-invalid={invalidTime}
              />
            )}
            {invalidTime && time && <RequestErrorToast message={t('campaign.future')} />}
          </fieldset>
          <DialogFooter className='flex-row flex-wrap items-center justify-end gap-2 border-t p-4'>
            <div role='status' className='me-auto text-sm text-muted-foreground'>
              {count.isLoading ? (
                <Skeleton className='h-4 w-20' aria-label={t('common.loading')} />
              ) : (
                !count.error && t('campaign.count', { count: total })
              )}
            </div>
            <Button variant='outline' disabled={busy} onClick={close}>
              {t('announcements.cancel')}
            </Button>
            <Button
              disabled={!ready}
              onClick={() =>
                audience.kind === 'all' ? setConfirm(true) : void send(false)
              }
            >
              <Send />
              {t(scheduled ? 'campaign.schedule' : 'campaign.send')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <ConfirmDialog
        open={confirm}
        onOpenChange={setConfirm}
        title={t('campaign.confirm')}
        desc={t('campaign.confirmCount', { count: total })}
        isLoading={busy}
        disabled={!ready}
        confirmText={t(scheduled ? 'campaign.schedule' : 'campaign.send')}
        handleConfirm={() => void send(false)}
      />
      <ConfirmDialog
        open={discard}
        onOpenChange={setDiscard}
        title={t('campaign.discard')}
        desc={t('campaign.discardBody')}
        handleConfirm={onClose}
      />
    </>
  )
}
