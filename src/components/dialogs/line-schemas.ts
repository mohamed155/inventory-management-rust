import type { TFunction } from 'i18next';
import z from 'zod';

/** The line and discount rules the normal forms and the lines-only forms share. */
export const discountSchema = (t: TFunction) =>
  z
    .number({ error: t('number.invalid') })
    .min(0, t('Discount cannot be negative'))
    .optional();

export const saleLineSchema = (t: TFunction) =>
  z.object({
    id: z.string().min(1, t('Product is required')),
    quantity: z.number({ error: t('number.invalid') }).min(1, t('Quantity must be at least 1')),
    unitPrice: z.number({ error: t('number.invalid') }).min(0, t('Unit Price must be positive')),
  });

export const purchaseLineSchema = (t: TFunction) =>
  z
    .object({
      status: z.enum(['exist', 'add']),
      id: z.string().optional(),
      name: z.string().optional(),
      isExpirable: z.boolean(),
      productionDate: z.date().optional(),
      expirationDate: z.date().optional(),
      quantity: z.number({ error: t('number.invalid') }).min(1, t('Quantity must be at least 1')),
      unitPrice: z.number({ error: t('number.invalid') }).min(0, t('Unit Price must be positive')),
    })
    .refine((data) => !data.isExpirable || !!data.productionDate, {
      message: t('Production Date is required'),
      path: ['productionDate'],
    })
    .refine((data) => !data.isExpirable || !!data.expirationDate, {
      message: t('Expiration Date is required'),
      path: ['expirationDate'],
    })
    .refine(
      (data) =>
        !data.isExpirable ||
        !data.expirationDate ||
        !data.productionDate ||
        data.expirationDate > data.productionDate,
      {
        message: t('Expiration date can not be before production date'),
        path: ['expirationDate'],
      },
    );
