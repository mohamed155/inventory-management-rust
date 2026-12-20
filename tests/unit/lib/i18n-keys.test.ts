import { describe, expect, it } from 'vitest';
import ar from '../../../src/i18n/locales/ar.ts';
import en from '../../../src/i18n/locales/en.ts';

function collectKeys(obj: Record<string, unknown>, prefix = ''): string[] {
  return Object.keys(obj).flatMap((key) => {
    const fullKey = prefix ? `${prefix}.${key}` : key;
    const value = obj[key];
    if (value && typeof value === 'object' && !Array.isArray(value)) {
      return collectKeys(value as Record<string, unknown>, fullKey);
    }
    return [fullKey];
  });
}

describe('i18n translation key coverage', () => {
  it('every English key exists in the Arabic locale', () => {
    const enKeys = collectKeys(en as unknown as Record<string, unknown>);
    const arKeys = new Set(
      collectKeys(ar as unknown as Record<string, unknown>),
    );

    const missingKeys = enKeys.filter((key) => !arKeys.has(key));

    expect(missingKeys).toEqual([]);
  });

  it('every Arabic key exists in the English locale', () => {
    const arKeys = collectKeys(ar as unknown as Record<string, unknown>);
    const enKeys = new Set(collectKeys(en as unknown as Record<string, unknown>));

    const missingKeys = arKeys.filter((key) => !enKeys.has(key));

    expect(missingKeys).toEqual([]);
  });

  it.each([
    'Failed to delete purchase',
    'Failed to load purchase',
    'Failed to update purchase',
  ])('has a translated "%s" message in both locales', (key) => {
    const english = (en as Record<string, unknown>)[key];
    const arabic = (ar as Record<string, unknown>)[key];
    expect(typeof english).toBe('string');
    expect(typeof arabic).toBe('string');
    expect(arabic).not.toBe(english);
  });

  it.each([
    ['Update failed', 'فشل التحديث'],
    ['Check your connection and try again.', 'تحقق من الاتصال ثم حاول مرة أخرى.'],
    ['Remove the old app?', 'إزالة التطبيق القديم؟'],
    [
      'Your data has moved to this app. The old app is no longer needed. Your data stays on this computer.',
      'انتقلت بياناتك إلى هذا التطبيق، ولم تعد بحاجة إلى التطبيق القديم. تبقى بياناتك على هذا الجهاز.',
    ],
    ['Remove', 'إزالة'],
    ['Keep it', 'الإبقاء عليه'],
    ['The old app was removed.', 'تمت إزالة التطبيق القديم.'],
    ['The old app was not removed.', 'لم تتم إزالة التطبيق القديم.'],
    ['Customer not found in this inventory', 'العميل غير موجود في هذا المخزن'],
    ['Sale not found in this inventory', 'عملية البيع غير موجودة في هذا المخزن'],
    ['Payment Amount', 'المبلغ المدفوع'],
    ['Expired units to be sold', 'وحدات منتهية الصلاحية سيتم بيعها'],
    ['Expired products', 'منتجات منتهية الصلاحية'],
    ['Expired', 'منتهي الصلاحية'],
    ['ago', 'مضت'],
    [
      'Expiry warning and low stock threshold must be whole numbers of 0 or more',
      'يجب أن يكون تحذير انتهاء الصلاحية وحد المخزون المنخفض أعدادًا صحيحة تساوي 0 أو أكثر',
    ],
    [
      'New paid amount cannot exceed remaining cost',
      'لا يمكن أن يتجاوز المبلغ المدفوع الجديد التكلفة المتبقية',
    ],
  ])('has the required English and Arabic text for "%s"', (key, arabicText) => {
    expect((en as Record<string, unknown>)[key]).toBe(key);
    expect((ar as Record<string, unknown>)[key]).toBe(arabicText);
  });

  it('keeps the old payment label available in both locales', () => {
    expect((en as Record<string, unknown>)['New Paid Amount']).toBe('New Paid Amount');
    expect((ar as Record<string, unknown>)['New Paid Amount']).toBe('المبلغ المدفوع الجديد');
  });
});
