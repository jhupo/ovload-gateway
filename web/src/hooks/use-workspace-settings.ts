import { useErrorToast } from '@/hooks/use-error-toast'
import { useState } from 'react'
import { skipToken, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  workspaceSettingsApi,
  workspaceSettingsKey,
  type SettingsDocument,
  type SettingsKind,
  type FeatureSettingsValues,
} from '@/api/workspace-settings'
import { allows, useIdentitySession } from '@/stores/identity-session'

const visibilityKey = ['workspace-visibility'] as const

export function useWorkspaceVisibility() {
  const session = useIdentitySession((state) => state.session)
  const audience = session?.audience
  return useQuery({
    queryKey: [...visibilityKey, audience, session?.id],
    queryFn: audience
      ? ({ signal }) => workspaceSettingsApi.visibility(audience, signal)
      : skipToken,
    retry: false,
    staleTime: 15_000,
    refetchInterval: 30_000,
  })
}

export function usePageSettings<T>(fallback: T) {
  const state = useWorkspaceSettings('pages', fallback,
    (signal) => workspaceSettingsApi.load<T>('pages', signal),
    (snapshot, values) => workspaceSettingsApi.save(snapshot.revision, values)
  )
  return { ...state, save: (values = state.draft) => state.submit(values, undefined) }
}

export function useFeatureSettings(fallback: FeatureSettingsValues) {
  const state = useWorkspaceSettings(
    'features', fallback, workspaceSettingsApi.features, workspaceSettingsApi.saveFeatures
  )
  return {
    ...state,
    hasAuditSecrets: state.snapshot?.has_audit_secrets ?? {},
    save: state.submit,
  }
}

function useWorkspaceSettings<T, Document extends SettingsDocument<T>, Extras>(
  kind: SettingsKind,
  fallback: T,
  load: (signal?: AbortSignal) => Promise<Document>,
  save: (snapshot: Document, value: T, extras: Extras) => Promise<Document>
) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const session = useIdentitySession((state) => state.session)
  useIdentitySession((state) => state.grants)
  const canManage =
    session?.audience === 'management' && allows('security.settings.manage')
  const queryKey = workspaceSettingsKey(kind, session?.id)
  // Each settings kind already identifies its loader and response shape.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const query = useQuery({
    queryKey,
    queryFn: ({ signal }) => load(signal),
    enabled: canManage,
    staleTime: Infinity,
    retry: false,
  })
  const [editing, setEditing] = useState<Document | null>(null)
  const snapshot = editing ?? query.data
  useErrorToast(snapshot && query.error?.message, `workspace-settings-${kind}`, { retry: query.refetch, busy: query.isFetching })
  const draft = snapshot?.values ?? fallback
  const dirty =
    !!editing &&
    JSON.stringify(editing.values) !== JSON.stringify(query.data?.values)
  const mutation = useMutation({
    onError: undefined,
    mutationFn: ({ values, extras }: { values: T; extras: Extras }) => {
      if (!snapshot) throw new Error('Settings are unavailable')
      return save(snapshot, values, extras)
    },
    onSuccess: async (result) => {
      if (useIdentitySession.getState().session?.id !== session?.id) return
      client.setQueryData(queryKey, result)
      setEditing(null)
      await Promise.all([
        client.invalidateQueries({ queryKey: visibilityKey }),
        kind === 'pages'
          ? client.invalidateQueries({ queryKey: ['channel-status'] })
          : Promise.resolve(),
      ])
      toast.success(t('generalSettings.saved'))
    },
  })
  return {
    snapshot,
    draft,
    dirty,
    canManage,
    ready: !!snapshot,
    error: query.error,
    refetch: query.refetch,
    fetching: query.isFetching,
    saveError: mutation.error,
    saving: mutation.isPending,
    busy: query.isPending || mutation.isPending,
    blocked: !canManage || !snapshot || mutation.isPending,
    setDraft(values: T) {
      if (snapshot) setEditing({ ...snapshot, values })
    },
    submit(values: T, extras: Extras) {
      if (snapshot && canManage && !mutation.isPending)
        return mutation.mutateAsync({ values, extras })
      return Promise.reject(new Error('Settings are unavailable'))
    },
    reset() {
      mutation.reset()
      setEditing(null)
      void query.refetch()
    },
  }
}
