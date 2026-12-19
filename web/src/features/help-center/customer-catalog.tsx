import { useState } from 'react'
import { skipToken, useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { apiRequest } from '@/api/client'
import { modelKeyGroupsQuery } from '@/api/model-keys'
import { useIdentitySession } from '@/stores/identity-session'
import { QueryState } from '@/components/query-state'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'

export function CustomerCatalog() {
  const { t } = useTranslation()
  const owner = useIdentitySession(state => state.session?.audience === 'customer' ? state.session.id : undefined)
  const [selected, setSelected] = useState('')
  const grants = useQuery(modelKeyGroupsQuery(owner))
  const group = grants.data?.find(entry => entry.id === selected) ?? grants.data?.[0]
  const catalog = useQuery({
    queryKey: ['customer-models', owner, group?.id], enabled: !!owner && !!group,
    queryFn: group ? ({ signal }) => apiRequest<{ items: string[] }>('customer', '/models?group_id=' + encodeURIComponent(group.id), { signal }).then(result => result.data.items) : skipToken,
  })
  const failed = grants.isError ? grants : catalog.isError ? catalog : undefined
  return (
    <Card>
      <CardHeader><CardTitle>{t('customerAccess.models')}</CardTitle></CardHeader>
      <CardContent className='space-y-3'>
        {group && (
          <Select value={group.id} onValueChange={setSelected}>
            <SelectTrigger
              aria-label={t('customerAccess.group')}
              className='min-h-11 min-w-0 max-w-full'
            >
              <SelectValue placeholder={t('customerAccess.group')} />
            </SelectTrigger>
            <SelectContent>
              {grants.data?.map((entry) => (
                <SelectItem key={entry.id} value={entry.id}>
                  {entry.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
        {failed ? <QueryState error={failed.error} retry={failed.refetch} busy={failed.isFetching} />
          : grants.isPending || (group && catalog.isPending) ? <QueryState />
          : !group ? <p>{t('customerAccess.noGroups')}</p>
          : !catalog.data?.length ? <p>{t('customerAccess.noModels')}</p>
          : <ul className='divide-y'>{catalog.data.map(model => <li className='flex items-center justify-between gap-3 py-1' key={model}>
            <code className='min-w-0 wrap-anywhere'>{model}</code>
            <Button className='shrink-0' variant='ghost' aria-label={t('common.copy') + ' ' + model} onClick={() => void navigator.clipboard.writeText(model).then(() => toast.success(t('helpCenter.copied'))).catch(() => toast.error(t('auth.error')))}>{t('common.copy')}</Button>
          </li>)}</ul>}
      </CardContent>
    </Card>
  )
}
