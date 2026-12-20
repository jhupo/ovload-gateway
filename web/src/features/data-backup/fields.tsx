import type { ComponentProps } from 'react'
import type { BackupSettings } from '@/api/backups'
import { Input } from '@/components/ui/input'
import { FieldLayout } from '@/components/field-layout'

export function deriveS3Defaults(
  endpoint: string,
  saved?: Pick<BackupSettings, 'endpoint' | 'region' | 'forcePathStyle'>
) {
  const savedEndpoint = saved?.endpoint?.trim()
  const matching =
    savedEndpoint && endpoint.trim() === savedEndpoint ? saved : undefined
  if (matching?.region?.trim()) {
    return {
      forcePathStyle: matching.forcePathStyle,
      region: matching.region,
    }
  }

  let hostname = ''
  try {
    hostname = new URL(endpoint).hostname.replace(/\.$/, '')
  } catch {
    // Disabled image storage may have no endpoint.
  }
  const forcePathStyle = ![
    '.amazonaws.com',
    '.aliyuncs.com',
    '.myqcloud.com',
    '.myhuaweicloud.com',
  ].some((suffix) => hostname.endsWith(suffix))
  const region = hostname.endsWith('.r2.cloudflarestorage.com')
    ? 'auto'
    : /^s3[.-]([a-z]{2}(?:-[a-z0-9]+)+)\.amazonaws\.com$/.exec(hostname)?.[1] ??
      /^oss-([^.]+)\.aliyuncs\.com$/.exec(hostname)?.[1] ??
      /^cos\.([^.]+)\.myqcloud\.com$/.exec(hostname)?.[1]
  return {
    forcePathStyle: matching?.forcePathStyle ?? forcePathStyle,
    region: region ?? 'auto',
  }
}

export function BackupField({
  label,
  ...props
}: ComponentProps<typeof Input> & { id: string; label: string }) {
  return (
    <FieldLayout id={props.id} label={label}>
      <Input
        autoComplete={props.type === 'password' ? 'new-password' : 'off'}
        {...props}
      />
    </FieldLayout>
  )
}
