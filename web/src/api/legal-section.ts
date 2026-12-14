import { z } from 'zod'

export const legalSectionSchema = z.object({
  id: z.string().min(1),
  level: z.union([z.literal(2), z.literal(3)]),
  title: z.string().min(1),
  markdown: z.string(),
})

export type LegalSection = z.infer<typeof legalSectionSchema>
