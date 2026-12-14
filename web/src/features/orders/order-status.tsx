import { useTranslation } from 'react-i18next'
import type { OrderStatus } from '@/api/contracts/commerce'
import { Badge } from '@/components/ui/badge'

const colors = {
  paid: 'bg-badge-success text-badge-success-foreground',
  pending: 'bg-badge-warning text-badge-warning-foreground',
  cancelled: 'bg-badge-neutral text-badge-neutral-foreground',
  refunded: 'bg-badge-info text-badge-info-foreground',
  expired: 'bg-badge-neutral text-badge-neutral-foreground',
  failed: 'bg-badge-danger text-badge-danger-foreground',
} satisfies Record<OrderStatus, string>

export function orderStatusLabel(status: OrderStatus) {
  return status === 'expired' || status === 'failed'
    ? `integrationSettings.status.${status}`
    : `orders.${status}`
}

export function OrderStatusBadge({ status }: { status: OrderStatus }) {
  const { t } = useTranslation()
  return (
    <Badge variant='outline' className={`border-transparent font-normal ${colors[status]}`}>
      {t(orderStatusLabel(status))}
    </Badge>
  )
}
