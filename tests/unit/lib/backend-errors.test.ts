import i18n from 'i18next';
import { beforeAll, describe, expect, it } from 'vitest';
import ar from '../../../src/i18n/locales/ar.ts';
import en from '../../../src/i18n/locales/en.ts';
import { BackendError, isBackendErrorCode } from '../../../src/lib/backend-errors.ts';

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

  it.each([
    ['CUSTOMER_NOT_IN_INVENTORY', 'en', 'Customer not found in this inventory'],
    ['CUSTOMER_NOT_IN_INVENTORY', 'ar', 'العميل غير موجود في هذا المخزن'],
    ['SALE_NOT_IN_INVENTORY', 'en', 'Sale not found in this inventory'],
    ['SALE_NOT_IN_INVENTORY', 'ar', 'عملية البيع غير موجودة في هذا المخزن'],
  ] as const)('%s has its %s translation', async (code, language, message) => {
    await i18n.changeLanguage(language);

    expect(new BackendError(code).message).toBe(message);
  });

  it.each([
    ['en', 'Expiry warning and low stock threshold must be whole numbers of 0 or more'],
    ['ar', 'يجب أن يكون تحذير انتهاء الصلاحية وحد المخزون المنخفض أعدادًا صحيحة تساوي 0 أو أكثر'],
  ] as const)('INVALID_DASHBOARD_SETTING has its %s translation', async (language, message) => {
    await i18n.changeLanguage(language);

    expect(
      new BackendError('INVALID_DASHBOARD_SETTING', 'days').message,
    ).toBe(message);
  });
});

describe('conflict resolution error codes (spec 012, IPC contract)', () => {
  it.each([
    'CONFLICT_CHANGED',
    'CONFLICT_CLOSED',
    'RESOLUTION_NOT_ALLOWED',
    'CHOICE_NOT_AVAILABLE',
    'CHOICE_INCOMPLETE',
    'USERNAME_HELD',
  ])('%s has a text in English and Arabic', async (code) => {
    expect(isBackendErrorCode(code)).toBe(true);
    if (!isBackendErrorCode(code)) return;

    for (const [language, texts] of [['en', en], ['ar', ar]] as const) {
      await i18n.changeLanguage(language);
      const { message } = new BackendError(code);
      expect(message).toBe((texts as Record<string, string>)[`conflicts.error.${code}`]);
      expect(message).toEqual(expect.any(String));
    }
  });
});
