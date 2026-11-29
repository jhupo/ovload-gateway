import { useState } from 'react'
import { ArrowRight, Plus, Search, Trash2 } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { ConfigurationSection } from '@/components/configuration-section'
import { validModelMappingId } from './model-mappings-draft'

export function ModelMappingsSettings({
  value,
  disabled,
  error,
  onChange,
}: {
  value: Record<string, string>
  disabled: boolean
  error?: string
  onChange: (next: Record<string, string>) => void
}) {
  const [source, setSource] = useState('')
  const [target, setTarget] = useState('')
  const [filter, setFilter] = useState('')
  const [localError, setLocalError] = useState('')

  const entries = Object.entries(value).sort(([a], [b]) => a.localeCompare(b))
  const query = filter.trim().toLowerCase()
  const filtered = query
    ? entries.filter(
        ([s, t]) =>
          s.toLowerCase().includes(query) || t.toLowerCase().includes(query)
      )
    : entries

  function addMapping() {
    const s = source.trim()
    const t = target.trim()
    if (!validModelMappingId(s) || !validModelMappingId(t)) {
      setLocalError('请输入有效的模型 ID（非空、不可包含控制字符或以 __ 开头）')
      return
    }
    if (entries.length >= 512 && !(s in value)) {
      setLocalError('最多支持 512 条全局模型映射规则')
      return
    }
    setLocalError('')
    onChange({ ...value, [s]: t })
    setSource('')
    setTarget('')
  }

  function removeMapping(key: string) {
    const next = { ...value }
    delete next[key]
    onChange(next)
  }

  return (
    <ConfigurationSection
      title='全局模型映射'
      action={
        <Badge variant='secondary' className='font-mono text-xs tabular-nums'>
          {entries.length} / 512
        </Badge>
      }
    >
      <div className='space-y-4'>
        <div className='grid grid-cols-1 gap-3 sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)_auto] sm:items-end sm:gap-2'>
          <div className='min-w-0 space-y-1.5'>
            <Label htmlFor='model-mapping-source' className='text-xs'>
              客户端请求模型
            </Label>
            <Input
              id='model-mapping-source'
              value={source}
              disabled={disabled}
              placeholder='例如 gpt-4o-mini'
              className='h-9 font-mono text-xs'
              onChange={(e) => {
                setSource(e.target.value)
                if (localError) setLocalError('')
              }}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault()
                  addMapping()
                }
              }}
            />
          </div>
          <ArrowRight
            aria-hidden='true'
            className='mb-2.5 hidden size-4 text-muted-foreground sm:block'
          />
          <div className='min-w-0 space-y-1.5'>
            <Label htmlFor='model-mapping-target' className='text-xs'>
              上游目标模型
            </Label>
            <Input
              id='model-mapping-target'
              value={target}
              disabled={disabled}
              placeholder='例如 gpt-5-mini'
              className='h-9 font-mono text-xs'
              onChange={(e) => {
                setTarget(e.target.value)
                if (localError) setLocalError('')
              }}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault()
                  addMapping()
                }
              }}
            />
          </div>
          <Button
            type='button'
            size='sm'
            className='h-9'
            disabled={disabled || !source.trim() || !target.trim()}
            onClick={addMapping}
          >
            <Plus className='size-4' />
            添加映射
          </Button>
        </div>

        {(localError || error) && (
          <p role='alert' className='text-xs text-destructive'>
            {localError || '请检查模型映射规则格式'}
          </p>
        )}

        {entries.length > 0 && (
          <div className='relative max-w-xs'>
            <Search className='pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground' />
            <Input
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder='搜索映射规则…'
              className='h-8 pl-8 text-xs'
            />
          </div>
        )}

        <div className='overflow-hidden rounded-lg border bg-card'>
          {filtered.length > 0 ? (
            <ul className='divide-y'>
              {filtered.map(([s, t]) => (
                <li
                  key={s}
                  className='flex items-center justify-between gap-3 px-3.5 py-2.5 text-xs transition-colors hover:bg-muted/40'
                >
                  <div className='flex min-w-0 flex-1 flex-wrap items-center gap-2 font-mono'>
                    <code className='max-w-full min-w-0 break-all rounded bg-muted px-2 py-0.5 font-semibold text-foreground'>
                      {s}
                    </code>
                    <ArrowRight
                      aria-hidden='true'
                      className='size-3.5 shrink-0 text-muted-foreground'
                    />
                    <code className='max-w-full min-w-0 break-all rounded bg-primary/10 px-2 py-0.5 font-semibold text-primary'>
                      {t}
                    </code>
                  </div>
                  <Button
                    type='button'
                    variant='ghost'
                    size='icon-xs'
                    disabled={disabled}
                    aria-label={`删除映射 ${s}`}
                    className='text-muted-foreground hover:text-destructive'
                    onClick={() => removeMapping(s)}
                  >
                    <Trash2 className='size-3.5' />
                  </Button>
                </li>
              ))}
            </ul>
          ) : (
            <div className='px-4 py-8 text-center text-xs text-muted-foreground'>
              {entries.length > 0
                ? '没有匹配的模型映射规则'
                : '暂无全局模型映射规则，请求将按原始模型名直通路由'}
            </div>
          )}
        </div>
      </div>
    </ConfigurationSection>
  )
}
