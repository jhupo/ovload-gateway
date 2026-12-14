import { Globe } from 'lucide-react'
import { accountPlatform, isAccountPlatform } from '@/lib/upstream-platforms'
import { cn } from '@/lib/utils'

const icons = {
  openai: 'openai',
  claude: 'claude',
  gemini: 'googlegemini',
  xai: 'xai',
}

export function UpstreamPlatformIcon({
  provider,
  label,
  className,
}: {
  provider: string | null
  label?: string
  className?: string
}) {
  const platform = accountPlatform(provider ?? '')
  const size = cn('size-3 shrink-0', className)
  if (isAccountPlatform(platform)) {
    return <img src={`/images/providers/${icons[platform]}.svg`} alt={label ?? ''} className={cn(size, 'dark:invert')} />
  }

  return <Globe className={size} role={label ? 'img' : undefined} aria-label={label} aria-hidden={!label} />
}
