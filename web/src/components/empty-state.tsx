export function EmptyState({
  title,
  description,
}: {
  title: string
  description?: string
}) {
  return (
    <div className='mx-auto max-w-sm space-y-1 text-center'>
      <p className='text-sm font-medium text-foreground'>{title}</p>
      {description && <p className='text-sm text-muted-foreground'>{description}</p>}
    </div>
  )
}
