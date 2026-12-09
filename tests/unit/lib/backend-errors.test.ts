import i18n from 'i18next';
import { beforeAll, describe, expect, it } from 'vitest';
import ar from '../../../src/i18n/locales/ar.ts';
import en from '../../../src/i18n/locales/en.ts';
import { BackendError } from '../../../src/lib/backend-errors.ts';

beforeAll(async () => {
  await i18n.init({
    resources: {
      en: { translation: en },
      ar: { translation: ar },
    },
    lng: 'en',
    fallbackLng: 'en',
  });
});

describe('purchase backend error translations', () => {
  it.each([
    ['PROVIDER_NOT_IN_INVENTORY', 'en', 'Provider not found in this inventory'],
    ['PROVIDER_NOT_IN_INVENTORY', 'ar', 'المورد غير موجود في هذا المخزن'],
    ['PURCHASE_NOT_IN_INVENTORY', 'en', 'Purchase not found in this inventory'],
    ['PURCHASE_NOT_IN_INVENTORY', 'ar', 'عملية الشراء غير موجودة في هذا المخزن'],
    ['PURCHASE_STOCK_SOLD', 'en', 'Cannot delete: some purchased stock has already been sold'],
    ['PURCHASE_STOCK_SOLD', 'ar', 'لا يمكن الحذف: تم بيع جزء من الكمية المشتراة'],
    ['INSUFFICIENT_STOCK', 'en', 'Insufficient stock'],
    ['INSUFFICIENT_STOCK', 'ar', 'المخزون غير كافٍ'],
  ] as const)('%s has its %s translation', async (code, language, message) => {
    await i18n.changeLanguage(language);

    expect(new BackendError(code).message).toBe(message);
  });
});
